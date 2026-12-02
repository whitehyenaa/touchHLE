/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Minimal MP4 (ISO BMFF) H.264 video track reader + OpenH264 decoding, used
//! by `AVPlayer`.
//!
//! ponytail: assumes decode order == display order (no B-frames, true for the
//! Baseline-profile files games ship), ignores edit lists and the audio track.

use openh264::decoder::Decoder;
use openh264::formats::YUVSource;

struct Sample {
    offset: usize,
    size: usize,
    time: f64,
}

pub struct VideoStream {
    data: Vec<u8>,
    samples: Vec<Sample>,
    nal_length_size: usize,
    next: usize,
    decoder: Decoder,
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    /// Latest frame, RGBA, bottom-to-top rows (OpenGL order).
    pub frame: Option<Vec<u8>>,
}

fn be(b: &[u8], n: usize) -> u64 {
    b[..n].iter().fold(0, |a, &x| (a << 8) | x as u64)
}

/// Iterate over the boxes in `b`, yielding (type, body).
fn boxes(mut b: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    std::iter::from_fn(move || {
        if b.len() < 8 {
            return None;
        }
        let (mut size, mut hdr) = (be(b, 4) as usize, 8);
        if size == 1 && b.len() >= 16 {
            size = be(&b[8..], 8) as usize;
            hdr = 16;
        } else if size == 0 {
            size = b.len();
        }
        if size < hdr || size > b.len() {
            return None;
        }
        let item = (&b[4..8], &b[hdr..size]);
        b = &b[size..];
        Some(item)
    })
}

fn child<'a>(b: &'a [u8], kind: &[u8]) -> Option<&'a [u8]> {
    boxes(b).find(|(k, _)| *k == kind).map(|(_, v)| v)
}

fn path<'a>(b: &'a [u8], kinds: &[&[u8]]) -> Option<&'a [u8]> {
    kinds.iter().try_fold(b, |b, k| child(b, k))
}

/// Full-box entry table: (version/flags, count) header then entries.
fn table(b: &[u8], skip: usize, entry: usize) -> Option<impl Iterator<Item = &[u8]>> {
    let count = be(b.get(4 + skip..)?, 4) as usize;
    let body = b.get(8 + skip..8 + skip + count * entry)?;
    Some(body.chunks(entry))
}

struct Track<'a> {
    stbl: &'a [u8],
    timescale: f64,
    duration: f64,
}

fn video_track(moov: &[u8]) -> Option<Track<'_>> {
    boxes(moov)
        .filter(|(k, _)| *k == b"trak")
        .find_map(|(_, trak)| {
            let mdia = child(trak, b"mdia")?;
            let hdlr = child(mdia, b"hdlr")?;
            if hdlr.get(8..12)? != b"vide" {
                return None;
            }
            let mdhd = child(mdia, b"mdhd")?;
            let (timescale, duration) = if mdhd[0] == 1 {
                (be(&mdhd[20..], 4), be(&mdhd[24..], 8))
            } else {
                (be(&mdhd[12..], 4), be(&mdhd[16..], 4))
            };
            Some(Track {
                stbl: path(mdia, &[b"minf", b"stbl"])?,
                timescale: timescale as f64,
                duration: duration as f64 / timescale as f64,
            })
        })
}

/// Returns (annex-B SPS/PPS header, NAL length size, width, height).
fn parse_stsd(stsd: &[u8]) -> Option<(Vec<u8>, usize, u32, u32)> {
    let avc1 = child(stsd.get(8..)?, b"avc1")?;
    let (width, height) = (be(&avc1[24..], 2) as u32, be(&avc1[26..], 2) as u32);
    let avcc = child(avc1.get(78..)?, b"avcC")?;
    let nal_length_size = (avcc[4] & 3) as usize + 1;
    let mut header = Vec::new();
    let mut p = 5;
    for mask in [0x1f, 0xff] {
        // SPS count (low 5 bits), then PPS count.
        let n = (avcc[p] & mask) as usize;
        p += 1;
        for _ in 0..n {
            let len = be(&avcc[p..], 2) as usize;
            header.extend_from_slice(&[0, 0, 0, 1]);
            header.extend_from_slice(avcc.get(p + 2..p + 2 + len)?);
            p += 2 + len;
        }
    }
    Some((header, nal_length_size, width, height))
}

fn parse_samples(stbl: &[u8], timescale: f64) -> Option<Vec<Sample>> {
    let stsz = child(stbl, b"stsz")?;
    let fixed = be(&stsz[4..], 4) as usize;
    let count = be(&stsz[8..], 4) as usize;
    let sizes: Vec<usize> = if fixed != 0 {
        vec![fixed; count]
    } else {
        table(stsz, 4, 4)?.map(|e| be(e, 4) as usize).collect()
    };
    let chunks: Vec<usize> = if let Some(stco) = child(stbl, b"stco") {
        table(stco, 0, 4)?.map(|e| be(e, 4) as usize).collect()
    } else {
        table(child(stbl, b"co64")?, 0, 8)?
            .map(|e| be(e, 8) as usize)
            .collect()
    };
    // (first chunk, samples per chunk), 1-based chunks.
    let stsc: Vec<(usize, usize)> = table(child(stbl, b"stsc")?, 0, 12)?
        .map(|e| (be(e, 4) as usize, be(&e[4..], 4) as usize))
        .collect();
    let mut deltas = table(child(stbl, b"stts")?, 0, 8)?
        .flat_map(|e| std::iter::repeat_n(be(&e[4..], 4), be(e, 4) as usize));

    let mut samples = Vec::with_capacity(count);
    let (mut s, mut ticks) = (0, 0u64);
    for (ci, &chunk_offset) in chunks.iter().enumerate() {
        let per_chunk = stsc.iter().rev().find(|&&(first, _)| first <= ci + 1)?.1;
        let mut offset = chunk_offset;
        for _ in 0..per_chunk {
            let size = *sizes.get(s)?;
            samples.push(Sample {
                offset,
                size,
                time: ticks as f64 / timescale,
            });
            ticks += deltas.next().unwrap_or(0);
            offset += size;
            s += 1;
        }
    }
    Some(samples)
}

/// Convert length-prefixed NAL units to Annex B (start-code) form.
fn to_annex_b(sample: &[u8], nal_length_size: usize, out: &mut Vec<u8>) {
    let mut p = 0;
    while p + nal_length_size <= sample.len() {
        let len = be(&sample[p..], nal_length_size) as usize;
        p += nal_length_size;
        let Some(nal) = sample.get(p..p + len) else {
            break;
        };
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(nal);
        p += len;
    }
}

/// Width and height of the H.264 video track, without decoding anything.
pub fn natural_size(data: &[u8]) -> Option<(u32, u32)> {
    let track = video_track(child(data, b"moov")?)?;
    let (_, _, w, h) = parse_stsd(child(track.stbl, b"stsd")?)?;
    Some((w, h))
}

impl VideoStream {
    pub fn open(data: Vec<u8>) -> Result<Self, String> {
        let moov = child(&data, b"moov").ok_or("no moov box")?;
        let track = video_track(moov).ok_or("no video track")?;
        let stsd = child(track.stbl, b"stsd").ok_or("no stsd")?;
        let (header, nal_length_size, width, height) =
            parse_stsd(stsd).ok_or("not an H.264 (avc1/avcC) track")?;
        let samples = parse_samples(track.stbl, track.timescale).ok_or("bad sample tables")?;
        let duration = track.duration;
        let mut decoder = Decoder::new().map_err(|e| e.to_string())?;
        decoder.decode(&header).map_err(|e| e.to_string())?;
        Ok(VideoStream {
            data,
            samples,
            nal_length_size,
            next: 0,
            decoder,
            duration,
            width,
            height,
            frame: None,
        })
    }

    /// Decode every frame due by `time` (seconds). Returns true if `frame`
    /// changed.
    pub fn advance_to(&mut self, time: f64) -> bool {
        let mut packet = Vec::new();
        let mut changed = false;
        while self.next < self.samples.len() && self.samples[self.next].time <= time {
            let Sample { offset, size, .. } = self.samples[self.next];
            self.next += 1;
            let is_last = self.samples.get(self.next).is_none_or(|s| s.time > time);
            packet.clear();
            let Some(bytes) = self.data.get(offset..offset + size) else {
                continue;
            };
            to_annex_b(bytes, self.nal_length_size, &mut packet);
            let Ok(Some(yuv)) = self.decoder.decode(&packet) else {
                continue;
            };
            if !is_last {
                continue; // only convert the frame that will be shown
            }
            let (w, h) = yuv.dimensions();
            let mut rgba = vec![0u8; w * h * 4];
            yuv.write_rgba8(&mut rgba);
            // Flip to bottom-to-top rows for upload as GL pixels.
            let row = w * 4;
            let flipped: Vec<u8> = rgba.chunks_exact(row).rev().flatten().copied().collect();
            self.width = w as u32;
            self.height = h as u32;
            self.frame = Some(flipped);
            changed = true;
        }
        changed
    }
}

#[test]
fn test_to_annex_b_and_boxes() {
    let mut out = Vec::new();
    to_annex_b(&[0, 0, 0, 2, 0xaa, 0xbb, 0, 0, 0, 1, 0xcc], 4, &mut out);
    assert_eq!(out, [0, 0, 0, 1, 0xaa, 0xbb, 0, 0, 0, 1, 0xcc]);
    let b = [
        0, 0, 0, 12, b'f', b'r', b'e', b'e', 1, 2, 3, 4, 0, 0, 0, 8, b'm', b'o', b'o', b'v',
    ];
    let kinds: Vec<_> = boxes(&b).map(|(k, v)| (k.to_vec(), v.len())).collect();
    assert_eq!(kinds, [(b"free".to_vec(), 4), (b"moov".to_vec(), 0)]);
}

/// Decodes a real file: `TOUCHHLE_TEST_MP4=path cargo test mp4_decode -- --ignored`.
/// Writes the frame at 1s to `$TOUCHHLE_TEST_MP4.ppm`.
#[test]
#[ignore]
fn mp4_decode_real_file() {
    let path = std::env::var("TOUCHHLE_TEST_MP4").unwrap();
    let mut v = VideoStream::open(std::fs::read(&path).unwrap()).unwrap();
    assert!(v.duration > 0.0 && v.width > 0 && v.height > 0);
    assert!(v.advance_to(1.0));
    let (w, h) = (v.width as usize, v.height as usize);
    let frame = v.frame.as_ref().unwrap();
    assert_eq!(frame.len(), w * h * 4);
    let mut ppm = format!("P6 {w} {h} 255\n").into_bytes();
    for row in frame.chunks_exact(w * 4).rev() {
        row.chunks_exact(4)
            .for_each(|p| ppm.extend_from_slice(&p[..3]));
    }
    std::fs::write(format!("{path}.ppm"), ppm).unwrap();
    assert!(v.advance_to(v.duration + 1.0) || v.next == v.samples.len());
    println!(
        "duration {} size {}x{} samples {}",
        v.duration,
        w,
        h,
        v.samples.len()
    );
}

#[test]
#[ignore]
fn mp4_audio_real_file() {
    let path = std::env::var("TOUCHHLE_TEST_MP4").unwrap();
    let data = std::fs::read(&path).unwrap();
    let pcm = crate::audio::symphonia_formats::decode_symphonia_to_pcm(std::io::Cursor::new(data))
        .unwrap();
    println!(
        "audio {} Hz {} ch {} bytes",
        pcm.sample_rate,
        pcm.channels,
        pcm.bytes.len()
    );
    assert!(!pcm.bytes.is_empty());
}
