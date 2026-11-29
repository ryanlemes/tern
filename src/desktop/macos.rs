//! The native boundary. Cocoa objects and UI setup stay on the main thread;
//! asynchronous Launch Services completions send owned data back to GPUI.
mod configuration;

use std::{
    cell::Cell,
    ffi::c_void,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use async_channel::Sender;
use block2::RcBlock;
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained,
    runtime::AnyObject, sel,
};
use objc2_app_kit::{
    NSAccessibility, NSApplication, NSApplicationActivationPolicy,
    NSApplicationDidFinishLaunchingNotification, NSApplicationLaunchIsDefaultLaunchKey,
    NSCellImagePosition, NSImage, NSMenu, NSMenuItem, NSRunningApplication, NSStatusBar,
    NSStatusItem, NSVariableStatusItemLength, NSWorkspace, NSWorkspaceOpenConfiguration,
};
use objc2_foundation::{
    NSAppleEventDescriptor, NSAppleEventManager, NSArray, NSBundle, NSError, NSNotification,
    NSNotificationCenter, NSNumber, NSObject, NSObjectProtocol, NSString, NSURL,
};

use tern::{
    APP_ID, CHROME_ID,
    dispatch::{LaunchPlan, launch_plan, may_retry_in_safari},
    routing::Target,
};

pub(super) use configuration::{Editor, EditorCommand, EditorEffect};

const URL_EVENT: u32 = u32::from_be_bytes(*b"GURL");

pub(super) enum Event {
    Open {
        url: String,
        source: Option<String>,
    },
    ManualLaunch,
    Status,
    EditConfig,
    OpenToml,
    Configuration(EditorCommand),
    Reload,
    CheckUpdates {
        manual: bool,
    },
    UpdateChecked(Result<Option<super::updates::Release>, String>),
    ClearError,
    RegisterDefault,
    Quit,
    Error(String),
    DispatchFailed {
        bundle_id: String,
        safari_url: Option<String>,
        error: String,
    },
    RegistrationFinished {
        scheme: String,
        result: Result<(), String>,
    },
}

struct HandlerIvars {
    sender: Sender<Event>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = HandlerIvars]
    struct TernEventHandler;

    unsafe impl NSObjectProtocol for TernEventHandler {}

    impl TernEventHandler {
        #[unsafe(method(handleUrl:withReplyEvent:))]
        fn handle_url(&self, event: &NSAppleEventDescriptor, _reply: Option<&NSAppleEventDescriptor>) {
            // SAFETY: These selectors take standard four-byte Apple Event keywords.
            let direct: Option<Retained<NSAppleEventDescriptor>> =
                unsafe { msg_send![event, paramDescriptorForKeyword: u32::from_be_bytes(*b"----")] };
            let Some(url) = direct.and_then(|descriptor| descriptor.stringValue()) else {
                self.send(Event::Error("An incoming URL event had no URL parameter".into()));
                return;
            };
            let pid: Option<Retained<NSAppleEventDescriptor>> =
                unsafe { msg_send![event, attributeDescriptorForKeyword: u32::from_be_bytes(*b"spid")] };
            let source = pid
                .and_then(|descriptor| {
                    NSRunningApplication::runningApplicationWithProcessIdentifier(descriptor.int32Value())
                })
                .and_then(|app| app.bundleIdentifier())
                .map(|id| id.to_string());
            self.send(Event::Open { url: url.to_string(), source });
        }

        #[unsafe(method(launchFinished:))]
        fn launch_finished(&self, notification: &NSNotification) {
            // AppKit distinguishes ordinary launches from launches to open URLs.
            // This avoids a timer or flashing the setup window when a link arrives.
            let flag = notification
                .userInfo()
                .and_then(|info| info.objectForKey(unsafe { NSApplicationLaunchIsDefaultLaunchKey }));
            if flag
                .as_deref()
                .and_then(AnyObject::downcast_ref::<NSNumber>)
                .is_some_and(NSNumber::boolValue)
            {
                self.send(Event::ManualLaunch);
            }
        }

        #[unsafe(method(showStatus:))]
        fn show_status(&self, _sender: Option<&AnyObject>) { self.send(Event::Status); }
        #[unsafe(method(editConfig:))]
        fn edit_config(&self, _sender: Option<&AnyObject>) { self.send(Event::EditConfig); }
        #[unsafe(method(openToml:))]
        fn open_toml(&self, _sender: Option<&AnyObject>) { self.send(Event::OpenToml); }
        #[unsafe(method(reloadConfig:))]
        fn reload_config(&self, _sender: Option<&AnyObject>) { self.send(Event::Reload); }
        #[unsafe(method(checkUpdates:))]
        fn check_updates(&self, _sender: Option<&AnyObject>) { self.send(Event::CheckUpdates { manual: true }); }
        #[unsafe(method(registerDefault:))]
        fn register_default(&self, _sender: Option<&AnyObject>) { self.send(Event::RegisterDefault); }
        #[unsafe(method(quit:))]
        fn quit(&self, _sender: Option<&AnyObject>) { self.send(Event::Quit); }
    }
);

impl TernEventHandler {
    fn new(mtm: MainThreadMarker, sender: Sender<Event>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(HandlerIvars { sender });
        // SAFETY: NSObject's designated initializer, after initializing Rust ivars.
        unsafe { msg_send![super(this), init] }
    }

    fn send(&self, event: Event) {
        // Unbounded, event-driven channel; only fails once the app is shutting down.
        let _ = self.ivars().sender.try_send(event);
    }
}

pub(super) struct NativeBridge {
    handler: Retained<TernEventHandler>,
    status: Option<Retained<NSStatusItem>>,
    problem: Cell<bool>,
    event_manager: Retained<NSAppleEventManager>,
    notification_center: Retained<NSNotificationCenter>,
}

impl NativeBridge {
    /// Install before entering the run loop to capture cold-start URL events.
    pub(super) fn install(sender: Sender<Event>) -> Result<Self> {
        let mtm = MainThreadMarker::new().context("Tern must start on the main thread")?;
        // AppKit UI waits for GPUI to instantiate its NSApplication subclass.
        let bridge = Self {
            handler: TernEventHandler::new(mtm, sender),
            status: None,
            problem: Cell::new(false),
            event_manager: NSAppleEventManager::sharedAppleEventManager(),
            notification_center: NSNotificationCenter::defaultCenter(),
        };
        bridge.capture_urls();
        // SAFETY: launchFinished: takes one NSNotification and runs on the
        // main thread. The bridge retains the observer until Drop removes it.
        unsafe {
            bridge.notification_center.addObserver_selector_name_object(
                &bridge.handler,
                sel!(launchFinished:),
                Some(NSApplicationDidFinishLaunchingNotification),
                None,
            );
        }
        Ok(bridge)
    }

    pub(super) fn finish_launch(&mut self) -> Result<()> {
        // GPUI switches to Regular during didFinishLaunching. Reassert the
        // accessory policy and our URL handler after AppKit finishes launching.
        let mtm = self.handler.mtm();
        NSApplication::sharedApplication(mtm)
            .setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        self.capture_urls();

        let status =
            NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        self.status = Some(status.clone());
        let button = status
            .button(mtm)
            .context("Cannot create the menu bar item")?;
        button.setTitle(&NSString::from_str("Tern"));
        button.setToolTip(Some(&NSString::from_str("Tern · Browser routing")));
        button.setImagePosition(NSCellImagePosition::ImageRight);

        let menu = NSMenu::new(mtm);
        menu.setAutoenablesItems(false);
        let groups: &[&[_]] = &[
            &[
                ("Status…", sel!(showStatus:), ""),
                ("Edit Configuration…", sel!(editConfig:), ""),
                ("Set as Default Browser…", sel!(registerDefault:), ""),
            ],
            &[
                ("Open TOML in Editor…", sel!(openToml:), ""),
                ("Reload Configuration", sel!(reloadConfig:), ""),
            ],
            &[("Check for Updates…", sel!(checkUpdates:), "")],
            &[("Quit Tern", sel!(quit:), "q")],
        ];
        for (index, group) in groups.iter().enumerate() {
            if index > 0 {
                menu.addItem(&NSMenuItem::separatorItem(mtm));
            }
            for &(title, action, key) in *group {
                // SAFETY: Each selector is a menu action on the retained handler.
                let item = unsafe {
                    let item = NSMenuItem::initWithTitle_action_keyEquivalent(
                        NSMenuItem::alloc(mtm),
                        &NSString::from_str(title),
                        Some(action),
                        &NSString::from_str(key),
                    );
                    item.setTarget(Some(&self.handler));
                    item
                };
                menu.addItem(&item);
            }
        }
        status.setMenu(Some(&menu));
        Ok(())
    }

    pub(super) fn set_problem(&self, problem: bool) {
        if let Some(button) = self
            .status
            .as_ref()
            .and_then(|item| item.button(self.handler.mtm()))
        {
            if problem == self.problem.get() {
                return;
            }
            let image = problem
                .then(|| {
                    NSImage::imageWithSystemSymbolName_accessibilityDescription(
                        &NSString::from_str("exclamationmark.circle"),
                        Some(&NSString::from_str("Needs attention")),
                    )
                })
                .flatten();
            let label = if problem {
                "Tern · Routing needs attention"
            } else {
                "Tern · Browser routing"
            };
            let label = NSString::from_str(label);
            let title = if problem && image.is_none() {
                "Tern !"
            } else {
                "Tern"
            };
            button.setTitle(&NSString::from_str(title));
            button.setAccessibilityLabel(Some(&label));
            button.setToolTip(Some(&label));
            button.setImage(image.as_deref());
            self.problem.set(problem);
        }
    }

    fn capture_urls(&self) {
        // SAFETY: The selector matches the Apple Event handler signature and
        // the bridge retains its target until Drop unregisters it.
        unsafe {
            let _: () = msg_send![&*self.event_manager, setEventHandler: &*self.handler, andSelector: sel!(handleUrl:withReplyEvent:), forEventClass: URL_EVENT, andEventID: URL_EVENT];
        }
    }
}

impl Drop for NativeBridge {
    fn drop(&mut self) {
        // SAFETY: This is the observer registered by install. The bridge is
        // main-thread-only through its retained handler.
        unsafe {
            self.notification_center.removeObserver(&self.handler);
            let _: () = msg_send![&*self.event_manager, removeEventHandlerForEventClass: URL_EVENT, andEventID: URL_EVENT];
        }
        if let Some(status) = &self.status {
            NSStatusBar::systemStatusBar().removeStatusItem(status);
        }
    }
}

fn application_url(bundle_id: &str) -> Result<Retained<NSURL>> {
    let workspace = NSWorkspace::sharedWorkspace();
    workspace
        .URLForApplicationWithBundleIdentifier(&NSString::from_str(bundle_id))
        .with_context(|| format!("Browser is not installed: {bundle_id}"))
}

pub(super) fn installed(bundle_id: &str) -> bool {
    application_url(bundle_id).is_ok()
}

fn completion_error(error: *mut NSError) -> Result<(), String> {
    if error.is_null() {
        return Ok(());
    }
    // SAFETY: NSWorkspace supplies a valid NSError for the duration of its callback.
    // Domain/code avoid leaking URLs or profile paths through diagnostic messages.
    unsafe { Err(format!("{} (code {})", (*error).domain(), (*error).code())) }
}

/// Launch Services reports whether dispatch succeeded, not whether a browser
/// actually rendered the page. In particular, Chrome may forward to an existing process.
/// The desktop controller validates the URL before routing it here.
pub(super) fn dispatch(target: &Target, url: &str, sender: &Sender<Event>) -> Result<()> {
    ensure!(
        !target.bundle_id.eq_ignore_ascii_case(APP_ID),
        "Refusing to route to Tern"
    );
    ensure!(
        !target.requires_context() || target.bundle_id == CHROME_ID,
        "Unsupported browser context"
    );
    let app_url = application_url(&target.bundle_id)?;
    // Check the resolved bundle too, rather than trusting only the configured ID.
    let bundle =
        NSBundle::bundleWithURL(&app_url).context("Cannot inspect destination application")?;
    let resolved_id = bundle
        .bundleIdentifier()
        .context("Destination has no bundle ID")?
        .to_string();
    ensure!(
        !resolved_id.eq_ignore_ascii_case(APP_ID),
        "Destination resolves to Tern"
    );
    ensure!(
        resolved_id == target.bundle_id,
        "Resolved application identifier does not match the requested browser"
    );
    if let Some(profile) = &target.profile {
        let home = std::env::var_os("HOME").context("HOME is not set")?;
        let directory = PathBuf::from(home)
            .join("Library/Application Support/Google/Chrome")
            .join(profile);
        ensure!(
            directory.is_dir() && directory.join("Preferences").is_file(),
            "Chrome profile is missing or uninitialized: {profile}. Check chrome://version for the Profile Path."
        );
    }
    let configuration = NSWorkspaceOpenConfiguration::configuration();
    configuration.setActivates(true);
    let plan = launch_plan(target, url);
    let bundle_id = target.bundle_id.clone();
    let safari_url = may_retry_in_safari(target).then(|| url.to_owned());
    let sender = sender.clone();
    let completion = RcBlock::new(
        move |_app: *mut NSRunningApplication, error: *mut NSError| {
            if let Err(error) = completion_error(error) {
                let _ = sender.try_send(Event::DispatchFailed {
                    bundle_id: bundle_id.clone(),
                    safari_url: safari_url.clone(),
                    error,
                });
            }
        },
    );
    let workspace = NSWorkspace::sharedWorkspace();
    match plan {
        LaunchPlan::OpenUrl => {
            let nsurl =
                NSURL::URLWithString(&NSString::from_str(url)).context("macOS rejected the URL")?;
            workspace.openURLs_withApplicationAtURL_configuration_completionHandler(
                &NSArray::from_retained_slice(&[nsurl]),
                &app_url,
                &configuration,
                Some(&completion),
            );
        }
        LaunchPlan::ChromeArguments(args) => {
            // Arguments apply only to a new instance. Chrome's singleton protocol
            // forwards these to its running instance, including the selected profile.
            configuration.setCreatesNewApplicationInstance(true);
            let args: Vec<_> = args.iter().map(|arg| NSString::from_str(arg)).collect();
            configuration.setArguments(&NSArray::from_retained_slice(&args));
            workspace.openApplicationAtURL_configuration_completionHandler(
                &app_url,
                &configuration,
                Some(&completion),
            );
        }
    }
    Ok(())
}

#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn LSCopyDefaultHandlerForURLScheme(scheme: *const c_void) -> *mut c_void;
}

pub(super) fn default_handler(scheme: &str) -> Option<String> {
    let scheme = NSString::from_str(scheme);
    // SAFETY: CFString/NSString are toll-free bridged. The Copy function returns
    // an owned reference, transferred into Retained for exactly one release.
    unsafe {
        let result = LSCopyDefaultHandlerForURLScheme((&*scheme as *const NSString).cast());
        Retained::<NSString>::from_raw(result.cast()).map(|id| id.to_string())
    }
}

pub(super) fn register_default(sender: Sender<Event>) -> Result<()> {
    let bundle = NSBundle::mainBundle();
    ensure!(
        bundle
            .bundleIdentifier()
            .is_some_and(|id| id.to_string() == APP_ID),
        "Install and run Tern.app before setting it as the default browser"
    );
    let url = bundle.bundleURL();
    let workspace = NSWorkspace::sharedWorkspace();
    for scheme in ["http", "https"] {
        let sender = sender.clone();
        let completion = RcBlock::new(move |error: *mut NSError| {
            let _ = sender.try_send(Event::RegistrationFinished {
                scheme: scheme.into(),
                result: completion_error(error),
            });
        });
        workspace.setDefaultApplicationAtURL_toOpenURLsWithScheme_completionHandler(
            &url,
            &NSString::from_str(scheme),
            Some(&completion),
        );
    }
    Ok(())
}

pub(super) fn open_config(path: &Path) -> Result<()> {
    let path = std::path::absolute(path)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    match OpenOptions::new().write(true).create_new(true).open(&path) {
        Ok(mut file) => file.write_all(tern::config::EXAMPLE.as_bytes())?,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error.into()),
    }
    // -t opens the file in the default text editor.
    let status = std::process::Command::new("/usr/bin/open")
        .arg("-t")
        .arg(path)
        .status()?;
    ensure!(
        status.success(),
        "Cannot open the configuration in a text editor"
    );
    Ok(())
}

pub(super) fn reduce_transparency() -> bool {
    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceTransparency()
}

pub(super) fn instance_lock() -> Result<File> {
    let home = std::env::var_os("HOME").context("HOME is not set")?;
    let directory = PathBuf::from(home).join("Library/Caches").join(APP_ID);
    fs::create_dir_all(&directory)?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join("instance.lock"))?;
    if lock.try_lock().is_err() {
        bail!(
            "Tern is already running, or its instance lock is unavailable. Use its menu bar item to open Status."
        );
    }
    Ok(lock)
}
