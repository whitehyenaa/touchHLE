/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! `UIViewController`.
//!
//! Resources:
//! - [View Controller Programming Guide for iOS (Legacy)](https://developer.apple.com/library/archive/documentation/WindowsViews/Conceptual/ViewControllerPGforiOSLegacy/BasicViewControllers/BasicViewControllers.html)

use crate::frameworks::core_graphics::{CGFloat, CGRect};
use crate::frameworks::foundation::ns_run_loop::add_perform_request;
use crate::frameworks::foundation::ns_objc_runtime::NSStringFromClass;
use crate::frameworks::foundation::ns_string::{from_rust_string, get_static_str, to_rust_string};
use crate::frameworks::foundation::NSInteger;
use crate::frameworks::uikit::ui_application::{
    UIInterfaceOrientation, UIInterfaceOrientationPortrait,
};
use crate::frameworks::uikit::ui_view::set_view_controller;
use crate::objc::{
    id, msg, msg_class, nil, objc_classes, release, retain, todo_objc_setter, Class, ClassExports,
    HostObject, NSZonePtr,
};
use crate::Environment;

pub mod ui_navigation_controller;

const MODAL_FADE_SECONDS: f64 = 0.3;

/// Animate `view`'s alpha to `to` with a UIView animation block.
fn fade_view(env: &mut Environment, view: id, to: CGFloat) {
    () = msg_class![env; UIView beginAnimations:nil context:(crate::mem::ConstVoidPtr::null())];
    () = msg_class![env; UIView setAnimationDuration:MODAL_FADE_SECONDS];
    () = msg![env; view setAlpha:to];
    () = msg_class![env; UIView commitAnimations];
}

#[derive(Default)]
struct UIViewControllerHostObject {
    /// The root view.
    /// `UIView*`
    view: id,
    /// Nib name to be used at the load
    /// of the root view, may be nil.
    /// `NSString*`
    nib_name: id,
    /// Bundle to be used for load
    /// of the nib by name, may be nil.
    /// `NSBundle*`
    bundle: id,
}
impl HostObject for UIViewControllerHostObject {}

type UIModalTransitionStyle = NSInteger;

pub const CLASSES: ClassExports = objc_classes! {

(env, this, _cmd);

@implementation UIViewController: UIResponder

+ (id)allocWithZone:(NSZonePtr)_zone {
    let host_object = Box::<UIViewControllerHostObject>::default();
    env.objc.alloc_object(this, host_object, &mut env.mem)
}

// TODO: this should be a designated initializer
- (id)initWithNibName:(id)nib_name // NSString *
               bundle:(id)bundle { // NSBundle *
    retain(env, nib_name);
    retain(env, bundle);

    log_dbg!("[(UIViewController*){:?} initWithNibName:{:?} bundle:{:?}]", this, nib_name, bundle);
    if std::env::var_os("TOUCHHLE_DUMP_VIEWS").is_some() {
        let class = msg![env; this class];
        log!("SCENE {}", env.objc.get_class_name(class));
    }

    env.objc.borrow_mut::<UIViewControllerHostObject>(this).nib_name = nib_name;
    env.objc.borrow_mut::<UIViewControllerHostObject>(this).bundle = bundle;

    this
}

- (id)initWithCoder:(id)coder {
    let key_ns_string = get_static_str(env, "UIView");
    let view: id = msg![env; coder decodeObjectForKey:key_ns_string];

    () = msg![env; this setView:view];

    this
}

- (())dealloc {
    let &UIViewControllerHostObject { view, nib_name, bundle } = env.objc.borrow(this);

    if view != nil {
        set_view_controller(env, view, nil);
    }
    release(env, view);
    release(env, nib_name);
    release(env, bundle);

    crate::objc::dispose(env, this);
}

- (())loadView {
    let bundle: id = env.objc.borrow::<UIViewControllerHostObject>(this).bundle;
    let bundle: id = if bundle == nil {
        msg_class![env; NSBundle mainBundle]
    } else {
        bundle
    };

    let nib_name: id = get_nib_name(env, this, bundle);
    if nib_name != nil {
        // If we do have nib name, try to load it!
        log_dbg!(
            "Load {:?} view controller's view by nib, using name {}", this, to_rust_string(env, nib_name)
        );

        let nib: id = msg_class![env; UINib nibWithNibName:nib_name bundle:bundle];
        release(env, nib_name);

        // The NIB's File's Owner will be substituted by `this`,
        // implicitly loading the view as well
        let _: id = msg![env; nib instantiateWithOwner:this options:nil];

        let view = env.objc.borrow::<UIViewControllerHostObject>(this).view;
        // Having nil view at this point probably mean that
        // out nib's parsing is wrong.
        // Also we assume here the case of a "detached nib file"
        // TODO: support "integrated nib file"
        assert!(view != nil);

        return;
    };

    // As a last resort, use plain UIVIew for the root view
    let class: Class = msg![env; this class];
    log!("Unable to load {:?} {} view controller's view by nib, using plain UIView", this, env.objc.get_class_name(class).to_string());
    let view: id = msg_class![env; UIView alloc];
    // Docs are saying that "an empty UIView" is created,
    // but testing reveals that frame matches the screen one
    // (at least on the simulator)
    let screen: id = msg_class![env; UIScreen mainScreen];
    let app_frame: CGRect = msg![env; screen applicationFrame];
    let view: id = msg![env; view initWithFrame:app_frame];
    () = msg![env; this setView:view];
}

- (())setView:(id)new_view { // UIView*
    let host_obj = env.objc.borrow_mut::<UIViewControllerHostObject>(this);
    let old_view = std::mem::replace(&mut host_obj.view, new_view);
    if old_view != nil {
        set_view_controller(env, old_view, nil);
    }
    if new_view != nil {
        set_view_controller(env, new_view, this);
    }
    retain(env, new_view);
    release(env, old_view);
}
- (id)view {
    let view = env.objc.borrow_mut::<UIViewControllerHostObject>(this).view;
    if view == nil {
        () = msg![env; this loadView];
        let view = env.objc.borrow_mut::<UIViewControllerHostObject>(this).view;
        () = msg![env; this viewDidLoad];
        view
    } else {
        view
    }
}

// Usually overridden by the application
- (())viewDidLoad {
    log_dbg!("[(UIViewController*){:?} viewDidLoad]", this);
}
- (())viewWillAppear:(bool)animated {
    log_dbg!("[(UIViewController*){:?} viewWillAppear:{}]", this, animated);
}
- (())viewDidAppear:(bool)animated {
    log_dbg!("[(UIViewController*){:?} viewDidAppear:{}]", this, animated);
}
- (())viewWillDisappear:(bool)animated {
    log_dbg!("[(UIViewController*){:?} viewWillDisappear:{}]", this, animated);
}
- (())viewDidDisappear:(bool)animated {
    log_dbg!("[(UIViewController*){:?} viewDidDisappear:{}]", this, animated);
}

- (())setTitle:(id)title { // NSString *
    todo_objc_setter!(this, to_rust_string(env, title));
}
- (())setEditing:(bool)editing {
    todo_objc_setter!(this, editing);
}
- (())setWantsFullScreenLayout:(bool)wants {
    todo_objc_setter!(this, wants);
}
- (())setHidesBottomBarWhenPushed:(bool)hides {
    todo_objc_setter!(this, hides);
}
- (())setModalTransitionStyle:(UIModalTransitionStyle)style {
    todo_objc_setter!(this, style);
}

// View controller presentation (iOS 5+; the modal variants are iOS 2+).
// ponytail: every UIModalTransitionStyle is drawn as a cross-fade; real
// cover-vertical/flip need orientation-aware geometry (the app is landscape in
// a rotated portrait window). The presented view fills the key window.
- (())presentViewController:(id)vc
                   animated:(bool)animated
                 completion:(id)completion {
    let state = &mut env.framework_state.uikit.ui_view.ui_window;
    let window = state.key_window.or_else(|| state.windows.last().copied()).unwrap();
    retain(env, vc);
    if let Some(old) = env.framework_state.uikit.ui_view.ui_window.presented_view_controllers.insert(this, vc) {
        release(env, old);
    }
    let view: id = msg![env; vc view];
    let bounds: CGRect = msg![env; window bounds];
    () = msg![env; view setFrame:bounds];
    if animated {
        () = msg![env; view setAlpha:(0.0 as CGFloat)];
    }
    () = msg![env; window addSubview:view];
    if animated {
        fade_view(env, view, 1.0);
    }
    if completion != nil {
        let delay = if animated { Some(MODAL_FADE_SECONDS) } else { None };
        crate::libc::dispatch::post_block(env, completion, delay);
    }
}
- (())presentModalViewController:(id)vc
                        animated:(bool)animated {
    () = msg![env; this presentViewController:vc animated:animated completion:nil];
}

- (())dismissViewControllerAnimated:(bool)animated
                         completion:(id)completion {
    // Called on the presenter, or on the presented controller itself.
    let map = &env.framework_state.uikit.ui_view.ui_window.presented_view_controllers;
    let presenter = if map.contains_key(&this) {
        Some(this)
    } else {
        map.iter().find(|&(_, &v)| v == this).map(|(&k, _)| k)
    };
    if let Some(presenter) = presenter {
        let vc = env.framework_state.uikit.ui_view.ui_window.presented_view_controllers.remove(&presenter).unwrap();
        let view: id = msg![env; vc view];
        () = msg![env; vc viewWillDisappear:animated];
        if animated {
            // Fade out, then remove; the perform request keeps vc alive.
            fade_view(env, view, 0.0);
            let run_loop: id = msg_class![env; NSRunLoop mainRunLoop];
            let sel = env.objc.lookup_selector("_touchHLE_finishDismissal:").unwrap();
            add_perform_request(env, run_loop, vc, sel, completion, Some(MODAL_FADE_SECONDS), false);
            release(env, vc);
            return;
        }
        () = msg![env; view removeFromSuperview];
        () = msg![env; vc viewDidDisappear:false];
        release(env, vc);
    }
    if completion != nil {
        crate::libc::dispatch::post_block(env, completion, None);
    }
}
// Second half of an animated dismissal (after the fade-out).
- (())_touchHLE_finishDismissal:(id)completion {
    let view: id = msg![env; this view];
    () = msg![env; view removeFromSuperview];
    () = msg![env; view setAlpha:(1.0 as CGFloat)];
    () = msg![env; this viewDidDisappear:true];
    if completion != nil {
        crate::libc::dispatch::post_block(env, completion, None);
    }
}
- (())dismissModalViewControllerAnimated:(bool)animated {
    () = msg![env; this dismissViewControllerAnimated:animated completion:nil];
}

- (id)presentedViewController {
    env.framework_state.uikit.ui_view.ui_window.presented_view_controllers.get(&this).copied().unwrap_or(nil)
}
- (id)modalViewController {
    msg![env; this presentedViewController]
}
- (id)presentingViewController {
    env.framework_state.uikit.ui_view.ui_window.presented_view_controllers
        .iter().find(|&(_, &v)| v == this).map(|(&k, _)| k).unwrap_or(nil)
}
- (())setModalPresentationStyle:(NSInteger)_style {}
- (())dismissMoviePlayerViewControllerAnimated {
    log!("TODO: [(UIViewController*){:?} dismissMoviePlayerViewControllerAnimated]", this); // TODO
}

- (bool)shouldAutorotateToInterfaceOrientation:(UIInterfaceOrientation)interface_orientation {
    // iOS 6 apps declare orientations via supportedInterfaceOrientations
    // (a UIInterfaceOrientationMask, bit n = orientation n) instead.
    let sel = env.objc.lookup_selector("supportedInterfaceOrientations");
    if let Some(sel) = sel {
        let responds: bool = msg![env; this respondsToSelector:sel];
        if responds {
            let mask: u32 = msg![env; this supportedInterfaceOrientations];
            return mask & (1 << interface_orientation) != 0;
        }
    }
    interface_orientation == UIInterfaceOrientationPortrait
}

// UIResponder implementation
// From the Apple UIView docs regarding [UIResponder nextResponder]:
// "UIViewController similarly implements the method
// and returns its view’s superview."
// https://developer.apple.com/documentation/uikit/uiresponder/next?language=objc
- (id)nextResponder {
    let view = msg![env; this view];
    let next_responder = msg![env; view superview];
    log_dbg!("[(UIView*){:?} nextResponder] => {:?}", this, next_responder);
    next_responder
}

@end

};

/// A helper function to resolve suitable NIB name for a `view_controller`
/// in the `bundle`. Returns nil if fails.
///
/// Note: It's a responsibility of a caller to release the returned name
/// if not-nil!
fn get_nib_name(env: &mut Environment, view_controller: id, bundle: id) -> id {
    let provider_nib_name: id = env
        .objc
        .borrow::<UIViewControllerHostObject>(view_controller)
        .nib_name;
    if provider_nib_name != nil {
        // TODO: it's not clear how to handle situation when
        // provided nib name do not exist in the bundle.
        // It probably means that our bundle resource loading
        // is faulty, to check
        assert!(check_nib_exists(env, bundle, provider_nib_name));

        retain(env, provider_nib_name);
        return provider_nib_name;
    };

    let class: Class = msg![env; view_controller class];
    let class_name: id = NSStringFromClass(env, class);
    let class_name_str = to_rust_string(env, class_name);

    if let Some(name) = class_name_str.strip_suffix("Controller") {
        let ns_name: id = from_rust_string(env, name.to_string());
        if check_nib_exists(env, bundle, ns_name) {
            release(env, class_name);
            return ns_name;
        }
    }

    if check_nib_exists(env, bundle, class_name) {
        class_name
    } else {
        release(env, class_name);
        nil
    }
}

/// A helper function to check if `nib_name` NIB actually
/// existing in the `bundle`
fn check_nib_exists(env: &mut Environment, bundle: id, nib_name: id) -> bool {
    let type_: id = get_static_str(env, "nib");
    let res: id = msg![env; bundle pathForResource:nib_name ofType:type_];
    res != nil
}
