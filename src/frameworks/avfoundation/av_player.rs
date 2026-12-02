/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `AVPlayer`, `AVPlayerItem` and `AVPlayerLayer`.
//!
//! H.264 MP4 files are decoded (see [super::mp4_video]) and shown on any
//! `AVPlayerLayer` using the player; the compositor calls [update_videos]
//! every frame. When the video ends, AVPlayerItemDidPlayToEndTimeNotification
//! is posted.
//!
//! The audio track (if any) is decoded up front and played through OpenAL.
//!
//! ponytail: files that fail to decode "play" as one second of nothing.

use super::mp4_video::VideoStream;
use crate::audio::openal as al;
use crate::audio::openal::al_types::ALuint;
use crate::audio::symphonia_formats::decode_symphonia_to_pcm;
use crate::dyld::{ConstantExports, HostConstant};
use crate::frameworks::core_animation::ca_layer::set_presented_pixels;
use crate::frameworks::core_graphics::CGSize;
use crate::frameworks::foundation::ns_array;
use crate::frameworks::foundation::ns_string::get_static_str;
use crate::frameworks::foundation::ns_url::to_rust_path;
use crate::mem::{ConstVoidPtr, MutPtr, MutVoidPtr};
use crate::objc::{
    autorelease, id, msg, msg_class, msg_super, nil, objc_classes, release, retain, ClassExports,
    HostObject, NSZonePtr,
};
use crate::Environment;
use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Instant;

const AVPlayerItemDidPlayToEndTimeNotification: &str = "AVPlayerItemDidPlayToEndTimeNotification";
const AVPlayerStatusReadyToPlay: i32 = 1;

struct AVPlayerItemHostObject {
    url: id,
}
impl HostObject for AVPlayerItemHostObject {}

struct AVAssetTrackHostObject {
    natural_size: CGSize,
}
impl HostObject for AVAssetTrackHostObject {}

struct AVPlayerHostObject {
    item: id,
    rate: f32,
}
impl HostObject for AVPlayerHostObject {}

thread_local! {
    /// AVPlayerLayer -> retained AVPlayer (the layer reuses CALayer's host
    /// object, so its extra property lives here).
    static LAYER_PLAYERS: RefCell<HashMap<id, id>> = RefCell::new(HashMap::new());
    /// KVO registrations waiting for their one notification:
    /// (observed object, observer, retained key path, context).
    static PENDING_KVO: RefCell<Vec<(id, id, id, MutVoidPtr)>> = const { RefCell::new(Vec::new()) };
    /// AVPlayer -> playback state.
    static PLAYBACKS: RefCell<HashMap<id, Playback>> = RefCell::new(HashMap::new());
}

struct Playback {
    item: id,
    stream: Option<VideoStream>,
    /// OpenAL (buffer, source) for the audio track.
    audio: Option<(ALuint, ALuint)>,
    /// Seconds played before the current `started`.
    base: f64,
    /// Clip length (1s stand-in if it couldn't be decoded).
    length: f64,
    started: Option<Instant>,
}
impl Playback {
    fn time(&self) -> f64 {
        self.base + self.started.map_or(0.0, |s| s.elapsed().as_secs_f64())
    }
    fn duration(&self) -> f64 {
        self.length
    }
}

fn open_playback(env: &mut Environment, item: id) -> Playback {
    let mut pb = Playback {
        item,
        stream: None,
        audio: None,
        base: 0.0,
        length: 1.0,
        started: None,
    };
    let url = env.objc.borrow::<AVPlayerItemHostObject>(item).url;
    if url == nil {
        return pb;
    }
    let path = to_rust_path(env, url);
    let Ok(data) = env.fs.read(&path) else {
        log!("AVPlayer: can't read {:?}", path);
        return pb;
    };
    if let Ok(pcm) = decode_symphonia_to_pcm(std::io::Cursor::new(data.clone())) {
        let format = if pcm.channels == 1 {
            al::AL_FORMAT_MONO16
        } else {
            al::AL_FORMAT_STEREO16
        };
        let ctx = env
            .framework_state
            .audio_toolbox
            .make_al_context_current(&mut env.openal_manager);
        let (mut buffer, mut source) = (0, 0);
        unsafe {
            ctx.GenBuffers(1, &mut buffer);
            ctx.BufferData(
                buffer,
                format,
                pcm.bytes.as_ptr().cast(),
                pcm.bytes.len() as _,
                pcm.sample_rate as _,
            );
            ctx.GenSources(1, &mut source);
            ctx.Sourcei(source, al::AL_BUFFER, buffer as _);
            assert_eq!(ctx.GetError(), 0);
        }
        pb.audio = Some((buffer, source));
    }
    match VideoStream::open(data) {
        Ok(stream) => {
            pb.length = stream.duration;
            pb.stream = Some(stream);
        }
        Err(e) => {
            log!("AVPlayer: can't decode {:?}: {}", path, e);
        }
    }
    pb
}

/// Play (true) or pause (false) the audio track.
fn set_audio_playing(env: &mut Environment, pb: &Playback, playing: bool) {
    let Some((_, source)) = pb.audio else { return };
    let ctx = env
        .framework_state
        .audio_toolbox
        .make_al_context_current(&mut env.openal_manager);
    unsafe {
        if playing {
            ctx.SourcePlay(source)
        } else {
            ctx.SourcePause(source)
        }
    }
}

fn free_audio(env: &mut Environment, audio: Option<(ALuint, ALuint)>) {
    let Some((buffer, source)) = audio else {
        return;
    };
    let ctx = env
        .framework_state
        .audio_toolbox
        .make_al_context_current(&mut env.openal_manager);
    unsafe {
        ctx.SourceStop(source);
        ctx.DeleteSources(1, &source);
        ctx.DeleteBuffers(1, &buffer);
    }
}

/// Called by the compositor each frame: decode due frames, show them on
/// player layers, and report finished items.
pub fn update_videos(env: &mut Environment) {
    let mut ended = Vec::new();
    let mut frames = Vec::new();
    PLAYBACKS.with(|p| {
        for (&player, pb) in p.borrow_mut().iter_mut() {
            if pb.started.is_none() {
                continue;
            }
            let t = pb.time();
            if let Some(stream) = pb.stream.as_mut() {
                if stream.advance_to(t) {
                    let frame = stream.frame.clone().unwrap();
                    frames.push((player, frame, stream.width, stream.height));
                }
            }
            if t >= pb.duration() {
                pb.base = pb.duration();
                pb.started = None;
                // The layer keeps its own copy of the last frame; free the
                // decoder (a replay seeks, which reopens the file).
                pb.stream = None;
                ended.push((player, pb.item));
            }
        }
    });
    if !frames.is_empty() {
        let layers: Vec<(id, id)> =
            LAYER_PLAYERS.with(|m| m.borrow().iter().map(|(&l, &p)| (l, p)).collect());
        for (player, frame, w, h) in frames {
            for &(layer, _) in layers.iter().filter(|(_, p)| *p == player) {
                set_presented_pixels(env, layer, frame.clone(), w, h);
            }
        }
    }
    for (player, item) in ended {
        let audio = PLAYBACKS.with(|p| {
            p.borrow_mut()
                .get_mut(&player)
                .and_then(|pb| pb.audio.take())
        });
        free_audio(env, audio);
        let name = get_static_str(env, AVPlayerItemDidPlayToEndTimeNotification);
        let center: id = msg_class![env; NSNotificationCenter defaultCenter];
        () = msg![env; center postNotificationName:name object:item];
    }
}

fn stop_playback(env: &mut Environment, player: id) {
    if let Some(pb) = PLAYBACKS.with(|p| p.borrow_mut().remove(&player)) {
        free_audio(env, pb.audio);
    }
}

/// CMTime {value: i64, timescale: i32, flags: u32, epoch: i64}
fn cm_time_constant(env: &mut Environment, timescale: i32, flags: u32) -> ConstVoidPtr {
    let ptr: MutPtr<u32> = env.mem.alloc(24).cast();
    for i in 0..6 {
        env.mem.write(ptr + i, 0);
    }
    env.mem.write(ptr + 2, timescale as u32);
    env.mem.write(ptr + 3, flags);
    ptr.cast_void().cast_const()
}

pub const CONSTANTS: ConstantExports = &[
    ("_AVMediaTypeAudio", HostConstant::NSString("soun")),
    (
        "_kCMTimeZero",
        HostConstant::Custom(|env| cm_time_constant(env, 1, 1)),
    ),
    (
        "_kCMTimeInvalid",
        HostConstant::Custom(|env| cm_time_constant(env, 0, 0)),
    ),
];

/// ponytail: players and items are ready immediately, so the only KVO change
/// a game can wait for (`status`, `tracks`, ...) is reported once, on the next
/// run loop tick after it registers. Real change tracking isn't needed here.
fn queue_kvo(env: &mut Environment, object: id, observer: id, key_path: id, context: MutVoidPtr) {
    let key_path: id = msg![env; key_path copy];
    PENDING_KVO.with(|p| p.borrow_mut().push((object, observer, key_path, context)));
    let sel = env.objc.lookup_selector("_touchHLEFireKVO").unwrap();
    () = msg![env; object performSelector:sel withObject:nil afterDelay:0.0f64];
}

fn fire_kvo(env: &mut Environment, object: id) {
    let due: Vec<_> = PENDING_KVO.with(|p| {
        let mut p = p.borrow_mut();
        let (due, rest) = p.drain(..).partition(|e| e.0 == object);
        *p = rest;
        due
    });
    for (object, observer, key_path, context) in due {
        let change: id = msg_class![env; NSDictionary dictionary];
        () = msg![env; observer observeValueForKeyPath:key_path ofObject:object change:change context:context];
        release(env, key_path);
    }
}

fn unqueue_kvo(env: &mut Environment, object: id, observer: id) {
    let gone: Vec<id> = PENDING_KVO.with(|p| {
        let mut p = p.borrow_mut();
        let (gone, rest) = p.drain(..).partition(|e| e.0 == object && e.1 == observer);
        *p = rest;
        gone.into_iter()
            .map(|e: (id, id, id, MutVoidPtr)| e.2)
            .collect()
    });
    for key_path in gone {
        release(env, key_path);
    }
}

fn set_item(env: &mut Environment, player: id, item: id) {
    if item != nil {
        retain(env, item);
    }
    let old = std::mem::replace(
        &mut env.objc.borrow_mut::<AVPlayerHostObject>(player).item,
        item,
    );
    if old != nil {
        release(env, old);
    }
}

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

@implementation AVPlayerItem: NSObject

+ (id)allocWithZone:(NSZonePtr)_zone {
    env.objc.alloc_object(this, Box::new(AVPlayerItemHostObject { url: nil }), &mut env.mem)
}
+ (id)playerItemWithURL:(id)url {
    let new: id = msg![env; this alloc];
    let new: id = msg![env; new initWithURL:url];
    autorelease(env, new)
}

- (id)initWithURL:(id)url {
    let url: id = msg![env; url copy];
    env.objc.borrow_mut::<AVPlayerItemHostObject>(this).url = url;
    this
}
- (())dealloc {
    let url = env.objc.borrow::<AVPlayerItemHostObject>(this).url;
    if url != nil {
        release(env, url);
    }
    env.objc.dealloc_object(this, &mut env.mem)
}
- (i32)status {
    AVPlayerStatusReadyToPlay
}
- (id)error {
    nil
}
- (id)tracks {
    // One video track sized from the file (games size their video views from
    // this); empty if the file isn't a readable H.264 MP4.
    let url = env.objc.borrow::<AVPlayerItemHostObject>(this).url;
    let size = if url == nil {
        None
    } else {
        let path = to_rust_path(env, url);
        env.fs.read(&path).ok().and_then(|data| super::mp4_video::natural_size(&data))
    };
    let tracks = match size {
        Some((w, h)) => {
            let natural_size = CGSize { width: w as f32, height: h as f32 };
            let class = env.objc.get_known_class("AVPlayerItemTrack", &mut env.mem);
            let track = env.objc.alloc_object(class, Box::new(AVAssetTrackHostObject { natural_size }), &mut env.mem);
            vec![track]
        }
        None => vec![],
    };
    let array = ns_array::from_vec(env, tracks);
    autorelease(env, array)
}
- (())addObserver:(id)observer
       forKeyPath:(id)key_path
          options:(u32)_options
          context:(MutVoidPtr)context {
    queue_kvo(env, this, observer, key_path, context);
}
- (())removeObserver:(id)observer forKeyPath:(id)_key_path {
    unqueue_kvo(env, this, observer);
}
- (())_touchHLEFireKVO {
    fire_kvo(env, this);
}

@end

@implementation AVPlayer: NSObject

+ (id)allocWithZone:(NSZonePtr)_zone {
    env.objc.alloc_object(this, Box::new(AVPlayerHostObject { item: nil, rate: 0.0 }), &mut env.mem)
}
+ (id)playerWithURL:(id)url {
    let new: id = msg![env; this alloc];
    let new: id = msg![env; new initWithURL:url];
    autorelease(env, new)
}
+ (id)playerWithPlayerItem:(id)item {
    let new: id = msg![env; this alloc];
    let new: id = msg![env; new initWithPlayerItem:item];
    autorelease(env, new)
}

- (id)initWithURL:(id)url {
    let item: id = msg_class![env; AVPlayerItem playerItemWithURL:url];
    msg![env; this initWithPlayerItem:item]
}
- (id)initWithPlayerItem:(id)item {
    set_item(env, this, item);
    this
}
- (())dealloc {
    stop_playback(env, this);
    set_item(env, this, nil);
    env.objc.dealloc_object(this, &mut env.mem)
}

- (id)currentItem {
    env.objc.borrow::<AVPlayerHostObject>(this).item
}
- (())replaceCurrentItemWithPlayerItem:(id)item {
    stop_playback(env, this);
    set_item(env, this, item);
}
- (i32)status {
    AVPlayerStatusReadyToPlay
}

- (())play {
    let item = env.objc.borrow::<AVPlayerHostObject>(this).item;
    env.objc.borrow_mut::<AVPlayerHostObject>(this).rate = 1.0;
    if item == nil {
        return;
    }
    let has = PLAYBACKS.with(|p| p.borrow().get(&this).is_some_and(|pb| pb.item == item));
    if !has {
        stop_playback(env, this);
        let pb = open_playback(env, item);
        PLAYBACKS.with(|p| p.borrow_mut().insert(this, pb));
    }
    let mut pb = PLAYBACKS.with(|p| p.borrow_mut().remove(&this)).unwrap();
    if pb.started.is_none() && pb.base < pb.duration() {
        pb.started = Some(Instant::now());
        set_audio_playing(env, &pb, true);
    }
    PLAYBACKS.with(|p| p.borrow_mut().insert(this, pb));
}
- (())pause {
    env.objc.borrow_mut::<AVPlayerHostObject>(this).rate = 0.0;
    if let Some(mut pb) = PLAYBACKS.with(|p| p.borrow_mut().remove(&this)) {
        pb.base = pb.time();
        pb.started = None;
        set_audio_playing(env, &pb, false);
        PLAYBACKS.with(|p| p.borrow_mut().insert(this, pb));
    }
}
// ponytail: the CMTime argument is ignored; the only seek games here use is
// to kCMTimeZero (replay), which restarts decoding from the first frame.
- (())seekToTime:(i64)_time {
    let item = PLAYBACKS.with(|p| p.borrow().get(&this).map(|pb| (pb.item, pb.started.is_some())));
    if let Some((item, playing)) = item {
        stop_playback(env, this);
        let mut pb = open_playback(env, item);
        if playing {
            pb.started = Some(Instant::now());
            set_audio_playing(env, &pb, true);
        }
        PLAYBACKS.with(|p| p.borrow_mut().insert(this, pb));
    }
}
- (f32)rate {
    env.objc.borrow::<AVPlayerHostObject>(this).rate
}
- (())setRate:(f32)rate {
    if rate > 0.0 {
        () = msg![env; this play];
    } else {
        () = msg![env; this pause];
    }
}
- (())setVolume:(f32)_volume {}
- (())setMuted:(bool)_muted {}
- (())setActionAtItemEnd:(i32)_action {}
- (id)error {
    nil
}
- (())addObserver:(id)observer
       forKeyPath:(id)key_path
          options:(u32)_options
          context:(MutVoidPtr)context {
    queue_kvo(env, this, observer, key_path, context);
}
- (())removeObserver:(id)observer forKeyPath:(id)_key_path {
    unqueue_kvo(env, this, observer);
}
- (())_touchHLEFireKVO {
    fire_kvo(env, this);
}

@end

// ponytail: AVPlayerItemTrack doubles as its own AVAssetTrack.
@implementation AVPlayerItemTrack: NSObject
- (id)assetTrack {
    this
}
- (id)mediaType {
    get_static_str(env, "vide")
}
- (CGSize)naturalSize {
    env.objc.borrow::<AVAssetTrackHostObject>(this).natural_size
}
- (bool)isEnabled {
    true
}
@end

@implementation AVPlayerLayer: CALayer

+ (id)playerLayerWithPlayer:(id)player {
    let layer: id = msg![env; this layer];
    () = msg![env; layer setPlayer:player];
    autorelease(env, layer)
}

- (())setPlayer:(id)player {
    if player != nil {
        retain(env, player);
    }
    let old = LAYER_PLAYERS.with(|m| {
        let mut m = m.borrow_mut();
        if player == nil { m.remove(&this) } else { m.insert(this, player) }
    });
    if let Some(old) = old {
        release(env, old);
    }
}
- (id)player {
    LAYER_PLAYERS.with(|m| m.borrow().get(&this).copied().unwrap_or(nil))
}
- (())setVideoGravity:(id)_gravity {}
- (id)videoGravity {
    get_static_str(env, "AVLayerVideoGravityResizeAspect")
}
- (bool)isReadyForDisplay {
    true
}
- (())dealloc {
    () = msg![env; this setPlayer:nil];
    msg_super![env; this dealloc]
}

@end

};
