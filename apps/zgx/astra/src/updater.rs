//! The packaged Mac app owns its update channel. No URL, download or
//! executable ever comes from a chat, script argument or connected server.
use objc2::{
    MainThreadMarker, msg_send,
    rc::{Allocated, Retained},
    runtime::{AnyClass, AnyObject},
};
use objc2_foundation::{NSBundle, NSString};
use std::{rc::Rc, time::Duration};
use zgx_script::{ScriptHost, Value};

struct Updates {
    controller: Retained<AnyObject>,
    _main: MainThreadMarker,
}

impl Updates {
    fn start(app: &NSBundle) -> Option<Self> {
        let main = MainThreadMarker::new()?;
        let path = format!("{}/Sparkle.framework", app.privateFrameworksPath()?);
        let bundle = NSBundle::bundleWithPath(&NSString::from_str(&path))?;
        if bundle.bundleIdentifier()?.to_string() != "org.sparkle-project.Sparkle" {
            return None;
        }
        // SAFETY: Load only our bundled, pinned framework, on the AppKit
        // thread. These are the public Sparkle 2 Objective-C signatures.
        // No framework is required to run unbundled builds or tests.
        unsafe {
            if !bundle.load() {
                return None;
            }
            let class = AnyClass::get(c"SPUStandardUpdaterController")?;
            let object: Allocated<AnyObject> = msg_send![class, alloc];
            let controller: Option<Retained<AnyObject>> = msg_send![object,
                initWithStartingUpdater: true,
                updaterDelegate: None::<&AnyObject>,
                userDriverDelegate: None::<&AnyObject>
            ];
            Some(Self {
                controller: controller?,
                _main: main,
            })
        }
    }

    fn automatic(&self, change: Value) -> bool {
        // SAFETY: the controller owns this SPUUpdater for its lifetime.
        unsafe {
            let updater: Retained<AnyObject> = msg_send![&*self.controller, updater];
            if let Value::Bool(on) = change {
                let _: () = msg_send![&*updater, setAutomaticallyChecksForUpdates: on];
            }
            msg_send![&*updater, automaticallyChecksForUpdates]
        }
    }

    fn check(&self) -> bool {
        // SAFETY: both objects are retained through this main-thread call.
        unsafe {
            let updater: Retained<AnyObject> = msg_send![&*self.controller, updater];
            let ready: bool = msg_send![&*updater, canCheckForUpdates];
            if ready {
                let _: () = msg_send![&*updater, checkForUpdates];
            }
            ready
        }
    }
}

pub(super) fn install(host: &ScriptHost) {
    let app = NSBundle::mainBundle();
    if !app
        .bundleIdentifier()
        .is_some_and(|id| id.to_string() == crate::ID)
    {
        return;
    }
    let string = |name| {
        let value = app.objectForInfoDictionaryKey(&NSString::from_str(name))?;
        Some(value.downcast_ref::<NSString>()?.to_string())
    };
    let (Some(build), Some(feed), Some(controller)) = (
        string("CFBundleVersion"),
        string("SUFeedURL"),
        Updates::start(&app),
    ) else {
        eprintln!("Zeron Jcode: desktop updater unavailable");
        return;
    };
    host.shared("jcode.desktop_build", build.as_str());
    let controller = Rc::new(controller);
    let settings = controller.clone();
    host.function("jcode.automatic_updates", move |value| {
        Value::Bool(settings.automatic(value))
    });
    host.async_action("jcode.check_updates", move |_| {
        let controller = controller.clone();
        let feed = feed.clone();
        async move {
            // GitHub returns 404 until the first appcast is published. Avoid
            // a misleading feed error. Let Sparkle handle all other outcomes,
            // including redirects, connectivity, version and signature checks.
            let (tx, mut rx) = zgx::task::latest();
            std::thread::Builder::new()
                .name("desktop-release".into())
                .spawn(move || {
                    let response = ureq::AgentBuilder::new()
                        .redirects(0)
                        .timeout(Duration::from_secs(5))
                        .build()
                        .head(&feed)
                        .call();
                    tx.send(matches!(response, Err(ureq::Error::Status(404, _))));
                })
                .map_err(|_| "Cannot check for releases")?;
            if rx.recv().await == Some(true) {
                return Ok(Value::from("unpublished"));
            }
            Ok(Value::from(if controller.check() {
                "started"
            } else {
                "busy"
            }))
        }
    });
}
