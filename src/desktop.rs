mod macos;
mod status;

use std::{cell::RefCell, fs::File, path::PathBuf, rc::Rc};

use anyhow::Result;
use async_channel::Sender;
use gpui::{App, Application, KeyBinding, WindowHandle};

use self::{
    macos::{Event, NativeBridge},
    status::{CloseStatus, Quit, StatusView},
};
use tern::{
    APP_ID,
    config::ConfigStore,
    dispatch::may_retry_in_safari,
    routing::{Request, Target},
};

type SharedState = Rc<RefCell<State>>;

struct State {
    config: ConfigStore,
    sender: Sender<Event>,
    _lock: File,
    native: NativeBridge,
    status_window: Option<WindowHandle<StatusView>>,
    last_error: Option<String>,
    http_handler: Option<String>,
    https_handler: Option<String>,
    registration_pending: usize,
    received_url: bool,
}

impl State {
    fn update_defaults(&mut self) {
        self.http_handler = macos::default_handler("http");
        self.https_handler = macos::default_handler("https");
    }

    fn is_default(&self) -> bool {
        self.http_handler.as_deref() == Some(APP_ID)
            && self.https_handler.as_deref() == Some(APP_ID)
    }

    fn setup_incomplete(&self) -> bool {
        !self.is_default() || self.config.error().is_some()
    }

    fn record_error(&mut self, message: String) {
        // No URL history or full URLs in diagnostics.
        self.last_error = Some(message);
    }

    fn open_url(&mut self, url: &str, source: Option<&str>) {
        self.received_url = true;
        self.config.refresh_if_changed();
        let request = match Request::parse(url, source) {
            Ok(request) => request,
            Err(error) => {
                self.record_error(error.to_string());
                return;
            }
        };
        let target = self.config.active().route(&request).target;
        if let Err(error) = macos::dispatch(target, url, &self.sender) {
            let fallback = may_retry_in_safari(target).then_some(url);
            let bundle_id = target.bundle_id.clone();
            self.dispatch_failure(&bundle_id, fallback, &format!("{error:#}"));
        }
    }

    fn dispatch_failure(&mut self, bundle_id: &str, safari_url: Option<&str>, error: &str) {
        let message = format!("Could not open {bundle_id}: {error}");
        if let Some(url) = safari_url {
            self.record_error(format!("{message}. Trying Safari."));
            if let Err(error) = macos::dispatch(&Target::safari(), url, &self.sender) {
                self.record_error(format!("Safari fallback failed: {error:#}"));
            }
        } else {
            self.record_error(message);
        }
    }

    fn update_menu(&self) {
        self.native
            .set_problem(self.config.error().is_some() || self.last_error.is_some());
    }
}

pub fn run(path: PathBuf, show_status: bool) -> Result<()> {
    let lock = macos::instance_lock()?;
    let (sender, receiver) = async_channel::unbounded();
    let application = Application::new();
    // Constructing GPUI installs its platform hooks. Replace only its URL-event
    // handler, preserving its delegate and its single native application loop.
    let native = NativeBridge::install(sender.clone())?;
    // GPUI can receive platform URL callbacks during initialization. Preserve
    // those requests even if a native sender descriptor is no longer available.
    let url_sender = sender.clone();
    application.on_open_urls(move |urls| {
        for url in urls {
            let _ = url_sender.try_send(Event::Open { url, source: None });
        }
    });
    let reopen_sender = sender.clone();
    application.on_reopen(move |_| {
        let _ = reopen_sender.try_send(Event::Status);
    });
    let state = Rc::new(RefCell::new(State {
        config: ConfigStore::new(path),
        sender,
        _lock: lock,
        native,
        status_window: None,
        last_error: None,
        http_handler: None,
        https_handler: None,
        registration_pending: 0,
        received_url: false,
    }));
    application.run(move |cx| {
        let native_ready = {
            let mut state = state.borrow_mut();
            match state.native.finish_launch() {
                Ok(()) => true,
                Err(error) => {
                    state.record_error(format!("Cannot initialize the menu bar: {error:#}"));
                    false
                }
            }
        };
        cx.bind_keys([
            KeyBinding::new("cmd-w", CloseStatus, Some("Status")),
            KeyBinding::new("cmd-q", Quit, Some("Status")),
        ]);
        state.borrow_mut().update_defaults();
        state.borrow().update_menu();
        if show_status || !native_ready {
            status::open(&state, cx);
        }
        // No idle polling: native events and completion callbacks wake this task.
        cx.spawn(async move |cx| {
            while let Ok(event) = receiver.recv().await {
                if cx.update(|cx| process_event(event, &state, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    });
    Ok(())
}

fn process_event(event: Event, state: &SharedState, cx: &mut App) {
    let mut show = false;
    {
        let mut state = state.borrow_mut();
        match event {
            Event::Open { url, source } => state.open_url(&url, source.as_deref()),
            Event::ManualLaunch => show = !state.received_url && state.setup_incomplete(),
            Event::Status => {
                state.config.refresh_if_changed();
                state.update_defaults();
                show = true;
            }
            Event::OpenConfig => {
                if let Err(error) = macos::open_config(state.config.path()) {
                    state.record_error(format!("Cannot open configuration: {error:#}"));
                }
                state.config.reload();
            }
            Event::Reload => {
                state.config.reload();
                state.update_defaults();
            }
            Event::ClearError => state.last_error = None,
            Event::RegisterDefault if state.registration_pending == 0 => {
                match macos::register_default(state.sender.clone()) {
                    Ok(()) => {
                        state.registration_pending = 2;
                        state.last_error = None;
                    }
                    Err(error) => {
                        state.record_error(format!("{error:#}"));
                        show = true;
                    }
                }
            }
            Event::RegisterDefault => {}
            Event::RegistrationFinished { scheme, result } => {
                state.registration_pending = state.registration_pending.saturating_sub(1);
                if let Err(error) = result {
                    state.record_error(format!("Could not register {scheme}: {error}"));
                }
                state.update_defaults();
            }
            Event::DispatchFailed {
                bundle_id,
                safari_url,
                error,
            } => {
                state.dispatch_failure(&bundle_id, safari_url.as_deref(), &error);
            }
            Event::Error(error) => state.record_error(error),
            Event::Quit => cx.quit(),
        }
        state.update_menu();
    }
    if show {
        status::open(state, cx);
    }
    cx.refresh_windows();
}
