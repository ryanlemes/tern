//! AppKit owns the controls and keyboard navigation. Its targets and delegates
//! queue commands for the existing desktop event loop.
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
};

use anyhow::{Result, ensure};
use async_channel::Sender;
use block2::RcBlock;
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained,
    runtime::ProtocolObject, sel,
};
use objc2_app_kit::{
    NSAccessibility, NSAlert, NSAlertFirstButtonReturn, NSAppearance, NSAppearanceCustomization,
    NSAppearanceNameAccessibilityHighContrastDarkAqua, NSAppearanceNameDarkAqua,
    NSBackingStoreType, NSBezelStyle, NSBezierPath, NSBorderType, NSBox, NSBoxType, NSButton,
    NSButtonType, NSColor, NSControl, NSControlStateValueOn, NSControlTextEditingDelegate, NSEvent,
    NSEventModifierFlags, NSFont, NSFontWeightSemibold, NSLineBreakMode, NSModalResponse,
    NSOpenPanel, NSPopUpButton, NSScrollView, NSSegmentedControl, NSTableColumn, NSTableRowView,
    NSTableView, NSTableViewColumnAutoresizingStyle, NSTableViewDataSource, NSTableViewDelegate,
    NSText, NSTextAlignment, NSTextField, NSTextFieldDelegate, NSTitlePosition, NSView,
    NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView,
    NSWindow, NSWindowDelegate, NSWindowStyleMask, NSWorkspace,
};
use objc2_foundation::{
    NSArray, NSBundle, NSIndexSet, NSNotification, NSObject, NSObjectProtocol, NSPoint, NSRect,
    NSSize, NSString, NSURL,
};
use tern::{
    APP_ID, CHROME_ID,
    config::{ConfigDraft, ConfigStore, RuleConfig, TargetConfig, ValidationField},
    routing::Request,
};

use super::Event;

const WIDTH: f64 = 888.;
const HEIGHT: f64 = 608.;
const EDGE: f64 = 24.;
const BODY: f64 = WIDTH - 2. * EDGE;
const LIST_WIDTH: f64 = 328.;
const PANE_TOP: f64 = 80.;
const PANE_HEIGHT: f64 = 440.;
const INSPECTOR_LEFT: f64 = EDGE + LIST_WIDTH + 16.;
const INSPECTOR_WIDTH: f64 = WIDTH - INSPECTOR_LEFT - EDGE;
const LIST_X: f64 = EDGE + 16.;
const LIST_CONTENT: f64 = LIST_WIDTH - 32.;
const FORM_X: f64 = INSPECTOR_LEFT + 16.;
const FORM_CONTENT: f64 = INSPECTOR_WIDTH - 32.;
const FOOTER: f64 = HEIGHT - 44.;

const TABS: isize = 1;
const ADD: isize = 2;
const DELETE: isize = 3;
const UP: isize = 4;
const DOWN: isize = 5;
const APPLY: isize = 6;
const CANCEL: isize = 7;
const SAVE: isize = 8;
const RELOAD: isize = 9;
const OPEN_TOML: isize = 10;
const CLOSE: isize = 11;
const CHOOSE_APP: isize = 12;
const BROWSER: isize = 13;
const FALLBACK: isize = 14;
const PREVIEW: isize = 15;
const DISCARD: isize = 16;
const FORM_CHANGED: isize = 17;

pub(in crate::desktop) enum EditorCommand {
    Control(isize),
    Select(usize),
    FormChanged,
    AppChosen(Option<String>),
    Resolved(Confirmation),
    Close,
    Quit,
}

#[derive(Clone, Copy)]
pub(in crate::desktop) enum Confirmation {
    Close,
    Quit,
    Reload,
}

pub(in crate::desktop) enum EditorEffect {
    None,
    RefreshStatus,
    Close,
    Quit,
    OpenToml,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Rules,
    Targets,
    Preview,
}

impl Page {
    const ALL: [Self; 3] = [Self::Rules, Self::Targets, Self::Preview];

    fn index(self) -> usize {
        Self::ALL.iter().position(|page| *page == self).unwrap()
    }
}

define_class!(
    #[unsafe(super(NSWindow, objc2_app_kit::NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Sender<Event>]
    struct ConfigurationWindow;

    unsafe impl NSObjectProtocol for ConfigurationWindow {}

    impl ConfigurationWindow {
        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, event: &NSEvent) -> bool {
            self.handle_shortcut(event) || self.forward_key(event)
        }
    }
);

impl ConfigurationWindow {
    fn new(sender: Sender<Event>, mtm: MainThreadMarker) -> Retained<Self> {
        let allocated = Self::alloc(mtm).set_ivars(sender);
        // SAFETY: Call NSWindow's designated initializer with a main-thread
        // allocation. Rust retains the window, so disable release on close.
        unsafe {
            let style = NSWindowStyleMask::Titled
                | NSWindowStyleMask::Closable
                | NSWindowStyleMask::Miniaturizable;
            let window: Retained<Self> = msg_send![
                super(allocated),
                initWithContentRect: rect(0., 0., WIDTH, HEIGHT),
                styleMask: style,
                backing: NSBackingStoreType::Buffered,
                defer: false
            ];
            window.setReleasedWhenClosed(false);
            window
        }
    }

    fn handle_shortcut(&self, event: &NSEvent) -> bool {
        let flags = event.modifierFlags();
        if !flags.contains(NSEventModifierFlags::Command)
            || flags.intersects(
                NSEventModifierFlags::Shift
                    | NSEventModifierFlags::Control
                    | NSEventModifierFlags::Option,
            )
        {
            return false;
        }
        let Some(key) = event.charactersIgnoringModifiers() else {
            return false;
        };
        let key = key.to_string().to_ascii_lowercase();
        if key == "q" {
            let _ = self.ivars().try_send(Event::Quit);
            return true;
        }
        // A menu bar app may have no Edit menu to forward these shortcuts.
        // Keep them local to the active text editor in this window.
        let Some(text) = self
            .firstResponder()
            .and_then(|responder| responder.downcast::<NSText>().ok())
        else {
            return false;
        };
        // SAFETY: These standard AppKit actions accept a nil sender.
        unsafe {
            match key.as_str() {
                "a" => text.selectAll(None),
                "c" => text.copy(None),
                "v" if text.isEditable() => text.paste(None),
                "x" if text.isEditable() => text.cut(None),
                _ => return false,
            }
        }
        true
    }

    fn forward_key(&self, event: &NSEvent) -> bool {
        // SAFETY: Forward the unhandled NSEvent to NSWindow's implementation.
        unsafe { msg_send![super(self), performKeyEquivalent: event] }
    }
}

define_class!(
    #[unsafe(super(NSTableRowView, NSView, objc2_app_kit::NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    struct ConfigurationRow;

    unsafe impl NSObjectProtocol for ConfigurationRow {}

    impl ConfigurationRow {
        #[unsafe(method(drawSelectionInRect:))]
        fn draw_selection_in_rect(&self, _: NSRect) {
            let mut frame = self.bounds();
            frame.origin.x += 2.;
            frame.origin.y += 2.;
            frame.size.width = (frame.size.width - 4.).max(0.);
            frame.size.height = (frame.size.height - 4.).max(0.);
            let color = if self.isEmphasized() {
                accent()
            } else {
                NSColor::colorWithSRGBRed_green_blue_alpha(0.17, 0.32, 0.28, 0.90)
            };
            color.setFill();
            NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(frame, 7., 7.).fill();
        }
    }
);

impl ConfigurationRow {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let allocated = Self::alloc(mtm).set_ivars(());
        // SAFETY: Invoke NSTableRowView's designated initializer on the main thread.
        unsafe { msg_send![super(allocated), initWithFrame: NSRect::ZERO] }
    }
}

struct HandlerState {
    sender: Sender<Event>,
    rows: RefCell<Vec<Vec<String>>>,
    rebuilding: Cell<bool>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = HandlerState]
    struct EditorHandler;

    unsafe impl NSObjectProtocol for EditorHandler {}

    unsafe impl NSWindowDelegate for EditorHandler {
        #[unsafe(method(windowShouldClose:))]
        fn window_should_close(&self, _: &NSWindow) -> bool {
            self.send(EditorCommand::Close);
            false
        }
    }

    unsafe impl NSTableViewDataSource for EditorHandler {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn number_of_rows_in_table_view(&self, _: &NSTableView) -> isize {
            self.ivars().rows.borrow().len() as isize
        }

    }

    unsafe impl NSTableViewDelegate for EditorHandler {
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn table_view_label(
            &self, _: &NSTableView, column: Option<&NSTableColumn>, row: isize,
        ) -> Option<Retained<NSView>> {
            (|| {
                let column = column?.identifier().to_string().parse::<usize>().ok()?;
                let rows = self.ivars().rows.borrow();
                let value = rows.get(usize::try_from(row).ok()?)?.get(column)?;
                let label = NSTextField::labelWithString(&NSString::from_str(value), self.mtm());
                label.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
                label.setToolTip(Some(&NSString::from_str(value)));
                // Keep the label at its intrinsic height when AppKit sizes the cell to the row.
                let cell = NSView::new(self.mtm());
                label.setTranslatesAutoresizingMaskIntoConstraints(false);
                cell.addSubview(&label);
                label.leadingAnchor().constraintEqualToAnchor(&cell.leadingAnchor()).setActive(true);
                label.trailingAnchor().constraintEqualToAnchor(&cell.trailingAnchor()).setActive(true);
                label.centerYAnchor().constraintEqualToAnchor(&cell.centerYAnchor()).setActive(true);
                Some(cell)
            })()
        }

        #[unsafe(method_id(tableView:rowViewForRow:))]
        fn table_view_row(&self, _: &NSTableView, _: isize) -> Option<Retained<NSTableRowView>> {
            Some(Retained::into_super(ConfigurationRow::new(self.mtm())))
        }

        #[unsafe(method(tableViewSelectionDidChange:))]
        fn table_view_selection_did_change(&self, notification: &NSNotification) {
            if self.ivars().rebuilding.get() {
                return;
            }
            if let Some(table) = notification.object().and_then(|object| object.downcast::<NSTableView>().ok())
                && let Ok(row) = usize::try_from(table.selectedRow())
            {
                self.send(EditorCommand::Select(row));
            }
        }
    }

    unsafe impl NSControlTextEditingDelegate for EditorHandler {
        #[unsafe(method(controlTextDidChange:))]
        fn control_text_did_change(&self, _: &NSNotification) {
            self.send(EditorCommand::FormChanged);
        }
    }

    unsafe impl NSTextFieldDelegate for EditorHandler {}

    impl EditorHandler {
        #[unsafe(method(ternConfigurationAction:))]
        fn action(&self, control: &NSControl) {
            self.send(EditorCommand::Control(control.tag()));
        }
    }
);

impl EditorHandler {
    fn new(sender: Sender<Event>, mtm: MainThreadMarker) -> Retained<Self> {
        let allocated = Self::alloc(mtm).set_ivars(HandlerState {
            sender,
            rows: RefCell::default(),
            rebuilding: Cell::new(false),
        });
        // SAFETY: NSObject's initializer runs after Rust ivars are installed.
        unsafe { msg_send![super(allocated), init] }
    }

    fn send(&self, command: EditorCommand) {
        let _ = self.ivars().sender.try_send(Event::Configuration(command));
    }

    fn bind(&self, control: &NSControl, tag: isize) {
        control.setTag(tag);
        // SAFETY: The editor retains this target until its controls are dropped.
        // The selector above takes the sending NSControl.
        unsafe {
            control.setTarget(Some(self));
            control.setAction(Some(sel!(ternConfigurationAction:)));
        }
    }
}

struct RuleForm {
    name: Retained<NSTextField>,
    domain: Retained<NSTextField>,
    subdomains: Retained<NSButton>,
    pattern: Retained<NSTextField>,
    source: Retained<NSTextField>,
    destination: Retained<NSPopUpButton>,
    destinations: Vec<String>,
}

impl RuleForm {
    fn value(&self) -> RuleConfig {
        RuleConfig {
            name: optional(&self.name),
            host: optional(&self.domain),
            include_subdomains: self.subdomains.state() == NSControlStateValueOn,
            url_pattern: optional(&self.pattern),
            source_app: optional(&self.source),
            target: selection(&self.destination, &self.destinations).unwrap_or_default(),
        }
    }
}

struct TargetForm {
    name: Retained<NSTextField>,
    bundle: Retained<NSTextField>,
    profile_label: Retained<NSTextField>,
    profile: Retained<NSTextField>,
    private: Retained<NSButton>,
    browsers: Retained<NSPopUpButton>,
}

impl TargetForm {
    fn value(&self) -> (String, TargetConfig) {
        let bundle_id = text_value(&self.bundle);
        let chrome = bundle_id == CHROME_ID;
        let target = TargetConfig {
            bundle_id,
            profile: if chrome {
                optional(&self.profile)
            } else {
                None
            },
            incognito: chrome && self.private.state() == NSControlStateValueOn,
        };
        (text_value(&self.name), target)
    }

    fn update_context(&self) {
        let chrome = text_value(&self.bundle) == CHROME_ID;
        self.profile_label.setHidden(!chrome);
        self.profile.setHidden(!chrome);
        self.private.setHidden(!chrome);
    }
}

struct PreviewForm {
    url: Retained<NSTextField>,
    source: Retained<NSTextField>,
    headline: Retained<NSTextField>,
    context: Retained<NSTextField>,
}

impl PreviewForm {
    fn show_route(&self, headline: &str, context: &str) {
        let headline = NSString::from_str(headline);
        let context = NSString::from_str(context);
        self.headline.setStringValue(&headline);
        self.headline.setToolTip(Some(&headline));
        self.context.setStringValue(&context);
        self.context.setToolTip(Some(&context));
        let height = self
            .headline
            .cell()
            .map(|cell| {
                cell.cellSizeForBounds(rect(0., 0., FORM_CONTENT, 96.))
                    .height
            })
            .unwrap_or(32.)
            .clamp(32., 96.);
        self.headline
            .setFrame(rect(FORM_X, 152., FORM_CONTENT, height));
        self.context
            .setFrame(rect(FORM_X, 164. + height, FORM_CONTENT, 112.));
    }

    fn clear_route(&self) {
        self.show_route("Test a link to see where it goes", "");
    }
}

enum Form {
    Rule(RuleForm),
    Target(TargetForm),
    Preview(PreviewForm),
}

pub(in crate::desktop) struct Editor {
    window: Retained<ConfigurationWindow>,
    blur: bool,
    form: Option<Form>,
    table: Option<Retained<NSTableView>>,
    tabs: Option<Retained<NSSegmentedControl>>,
    fallback: Option<Retained<NSPopUpButton>>,
    message: Option<Retained<NSTextField>>,
    save: Option<Retained<NSButton>>,
    discard: Option<Retained<NSButton>>,
    handler: Retained<EditorHandler>,
    path: PathBuf,
    draft: Result<ConfigDraft>,
    page: Page,
    selected: Option<usize>,
    adding: bool,
    browsers: Vec<(String, String)>,
}

impl Editor {
    pub(in crate::desktop) fn new(path: PathBuf, sender: Sender<Event>) -> Self {
        let mtm = MainThreadMarker::new().expect("Configuration runs on the main thread");
        let window = ConfigurationWindow::new(sender.clone(), mtm);
        window.setTitle(&NSString::from_str("Tern Configuration"));
        let blur = !super::reduce_transparency();
        let high_contrast =
            NSWorkspace::sharedWorkspace().accessibilityDisplayShouldIncreaseContrast();
        // SAFETY: These AppKit appearance names are immutable system constants.
        let appearance = unsafe {
            if high_contrast {
                NSAppearanceNameAccessibilityHighContrastDarkAqua
            } else {
                NSAppearanceNameDarkAqua
            }
        };
        window.setAppearance(NSAppearance::appearanceNamed(appearance).as_deref());
        window.setOpaque(!blur);
        window.setBackgroundColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.07,
            0.13,
            0.11,
            if blur { 0.0001 } else { 1. },
        )));
        window.setAutorecalculatesKeyViewLoop(true);
        window.center();
        let handler = EditorHandler::new(sender, mtm);
        window.setDelegate(Some(ProtocolObject::from_ref(&*handler)));
        let draft = ConfigDraft::read(&path);
        let mut editor = Self {
            window,
            blur,
            handler,
            path,
            draft,
            page: Page::Rules,
            selected: None,
            adding: false,
            form: None,
            table: None,
            tabs: None,
            fallback: None,
            message: None,
            save: None,
            discard: None,
            browsers: installed_browsers(),
        };
        editor.select_first();
        editor.render();
        editor
    }

    pub(in crate::desktop) fn show(&self) {
        self.window.makeKeyAndOrderFront(None);
        #[allow(deprecated)]
        objc2_app_kit::NSApplication::sharedApplication(self.window.mtm())
            .activateIgnoringOtherApps(true);
    }

    pub(in crate::desktop) fn close(&self) {
        self.window.close();
    }

    pub(in crate::desktop) fn show_error(&self, error: &str) {
        self.notice(error, true);
    }

    fn show_validation_error(&self, error: &anyhow::Error) {
        let text = format!("{error:#}");
        self.show_error(&text);
        let Some(field) = ValidationField::of(error) else {
            return;
        };
        let control: &NSView = match (&self.form, field) {
            (Some(Form::Rule(form)), ValidationField::Name) => &form.name,
            (Some(Form::Rule(form)), ValidationField::Domain) => &form.domain,
            (Some(Form::Rule(form)), ValidationField::Pattern) => &form.pattern,
            (Some(Form::Rule(form)), ValidationField::SourceApp) => &form.source,
            (Some(Form::Rule(form)), ValidationField::Destination) => &form.destination,
            (Some(Form::Target(form)), ValidationField::Name) => &form.name,
            (Some(Form::Target(form)), ValidationField::BundleId) => &form.bundle,
            (Some(Form::Target(form)), ValidationField::Profile) => &form.profile,
            _ => return,
        };
        control.setToolTip(Some(&NSString::from_str(&text)));
        self.window.makeFirstResponder(Some(control));
    }

    fn notice(&self, text: &str, is_error: bool) {
        if let Some(label) = &self.message {
            let text = NSString::from_str(text);
            label.setStringValue(&text);
            label.setToolTip(Some(&text));
            let color = if is_error {
                NSColor::systemRedColor()
            } else {
                NSColor::secondaryLabelColor()
            };
            label.setTextColor(Some(&color));
        }
    }

    fn select_first(&mut self) {
        self.adding = false;
        self.selected = self.draft.as_ref().ok().and_then(|draft| match self.page {
            Page::Rules if !draft.rules().is_empty() => Some(0),
            Page::Targets if !draft.targets().is_empty() => Some(0),
            _ => None,
        });
    }

    fn selected_target(&self, draft: &ConfigDraft) -> Option<String> {
        self.selected
            .and_then(|index| draft.targets().keys().nth(index))
            .cloned()
    }

    fn form_changed(&self) -> bool {
        if self.adding {
            return true;
        }
        let (Ok(draft), Some(form)) = (&self.draft, &self.form) else {
            return false;
        };
        match form {
            Form::Rule(form) => self.selected.is_some_and(|index| {
                draft
                    .rules()
                    .get(index)
                    .is_some_and(|rule| *rule != form.value())
            }),
            Form::Target(form) => {
                let (name, value) = form.value();
                self.selected_target(draft)
                    .is_some_and(|old| name != old || draft.targets()[&old] != value)
            }
            Form::Preview(_) => false,
        }
    }

    fn has_changes(&self) -> bool {
        self.form_changed() || self.draft.as_ref().is_ok_and(ConfigDraft::is_dirty)
    }

    fn update_edit_state(&self) {
        let dirty = self.has_changes();
        self.window.setDocumentEdited(dirty);
        if let Some(button) = &self.discard {
            button.setEnabled(dirty);
        }
        if let Some(button) = &self.save {
            button.setEnabled(dirty || self.draft.as_ref().is_ok_and(ConfigDraft::is_new));
        }
    }

    fn apply_form(&mut self) -> Result<()> {
        if !self.form_changed() {
            return Ok(());
        }
        let (Ok(draft), Some(form)) = (&self.draft, &self.form) else {
            return Ok(());
        };
        let mut candidate = draft.clone();
        match form {
            Form::Rule(form) => {
                let rule = form.value();
                if self.adding {
                    candidate.add_rule(rule);
                } else if let Some(index) = self.selected {
                    candidate.replace_rule(index, rule);
                }
                candidate.router()?;
                if self.adding {
                    self.selected = Some(candidate.rules().len() - 1);
                }
            }
            Form::Target(form) => {
                let (name, target) = form.value();
                let old = self.selected_target(draft);
                candidate.set_target(old.as_deref(), name.clone(), target)?;
                candidate.router()?;
                self.selected = candidate.targets().keys().position(|key| key == &name);
            }
            Form::Preview(_) => return Ok(()),
        }
        self.draft = Ok(candidate);
        self.adding = false;
        Ok(())
    }

    fn reload(&mut self, store: &mut ConfigStore) {
        self.draft = ConfigDraft::read(&self.path);
        store.reload();
        self.select_first();
        self.render();
    }

    fn confirm(&self, action: Confirmation) -> EditorEffect {
        if self.window.attachedSheet().is_some() {
            self.show();
            return EditorEffect::None;
        }
        if !self.has_changes() {
            return match action {
                Confirmation::Close => EditorEffect::Close,
                Confirmation::Quit => EditorEffect::Quit,
                Confirmation::Reload => EditorEffect::None,
            };
        }
        self.show();
        let alert = NSAlert::new(self.window.mtm());
        alert.setMessageText(&NSString::from_str("Discard unsaved changes?"));
        let explanation = match action {
            Confirmation::Reload => "Tern will load the configuration currently on disk.",
            _ => "Changes in this window will be lost.",
        };
        alert.setInformativeText(&NSString::from_str(explanation));
        alert.addButtonWithTitle(&NSString::from_str("Keep Editing"));
        alert.addButtonWithTitle(&NSString::from_str("Discard Changes"));
        let sender = self.handler.ivars().sender.clone();
        let completion = RcBlock::new(move |response: NSModalResponse| {
            if response == NSAlertFirstButtonReturn + 1 {
                let _ = sender.try_send(Event::Configuration(EditorCommand::Resolved(action)));
            }
        });
        alert.beginSheetModalForWindow_completionHandler(&self.window, Some(&completion));
        EditorEffect::None
    }

    pub(in crate::desktop) fn handle(
        &mut self,
        command: EditorCommand,
        store: &mut ConfigStore,
    ) -> EditorEffect {
        match command {
            EditorCommand::FormChanged | EditorCommand::Control(FORM_CHANGED) => {
                match &self.form {
                    Some(Form::Target(form)) => form.update_context(),
                    Some(Form::Preview(form)) => form.clear_route(),
                    _ => {}
                }
                self.update_edit_state();
                return EditorEffect::None;
            }
            EditorCommand::AppChosen(id) => {
                match (id, &self.form) {
                    (Some(id), Some(Form::Rule(form))) => {
                        form.source.setStringValue(&NSString::from_str(&id))
                    }
                    (Some(id), Some(Form::Target(form))) => {
                        form.bundle.setStringValue(&NSString::from_str(&id));
                        form.update_context();
                    }
                    (Some(id), Some(Form::Preview(form))) => {
                        form.source.setStringValue(&NSString::from_str(&id));
                        form.clear_route();
                    }
                    (None, _) => self.show_error("Choose an application with a bundle identifier."),
                    _ => {}
                }
                self.update_edit_state();
                return EditorEffect::None;
            }
            _ => {}
        }
        // Finish any field editing before reading controls or checking for changes.
        self.window.makeFirstResponder(None);
        let refresh = matches!(
            command,
            EditorCommand::Resolved(Confirmation::Reload)
                | EditorCommand::Control(RELOAD | DISCARD | SAVE)
        );
        let result = match command {
            EditorCommand::Close | EditorCommand::Control(CLOSE) => {
                return self.confirm(Confirmation::Close);
            }
            EditorCommand::Quit => return self.confirm(Confirmation::Quit),
            EditorCommand::Resolved(Confirmation::Close) => return EditorEffect::Close,
            EditorCommand::Resolved(Confirmation::Quit) => return EditorEffect::Quit,
            EditorCommand::Resolved(Confirmation::Reload) => {
                self.reload(store);
                Ok(())
            }
            EditorCommand::Control(RELOAD | DISCARD) => {
                if self.has_changes() {
                    return self.confirm(Confirmation::Reload);
                }
                self.reload(store);
                Ok(())
            }
            EditorCommand::Control(OPEN_TOML) => return EditorEffect::OpenToml,
            EditorCommand::Control(control) => self.control(control, store),
            EditorCommand::Select(index) => self.select(index),
            EditorCommand::FormChanged | EditorCommand::AppChosen(_) => unreachable!(),
        };
        self.update_edit_state();
        match result {
            Err(error) => {
                self.show_validation_error(&error);
                EditorEffect::None
            }
            Ok(()) if refresh => EditorEffect::RefreshStatus,
            Ok(()) => EditorEffect::None,
        }
    }

    fn select(&mut self, index: usize) -> Result<()> {
        if self.selected == Some(index) && !self.adding {
            return Ok(());
        }
        let target = self.draft.as_ref().ok().and_then(|draft| {
            (self.page == Page::Targets)
                .then(|| draft.targets().keys().nth(index).cloned())
                .flatten()
        });
        if let Err(error) = self.apply_form() {
            self.highlight_selection();
            return Err(error);
        }
        self.selected = if let (Some(target), Ok(draft)) = (target, &self.draft) {
            draft.targets().keys().position(|name| name == &target)
        } else {
            Some(index)
        };
        self.render();
        if let Some(table) = &self.table {
            self.window.makeFirstResponder(Some(table));
        }
        Ok(())
    }

    fn control(&mut self, tag: isize, store: &mut ConfigStore) -> Result<()> {
        match tag {
            TABS => {
                let tabs = self.tabs.as_ref().expect("segment action requires tabs");
                let index = tabs.selectedSegment() as usize;
                let Some(&page) = Page::ALL.get(index) else {
                    return Ok(());
                };
                if let Err(error) = self.apply_form() {
                    self.tabs
                        .as_ref()
                        .unwrap()
                        .setSelectedSegment(self.page.index() as isize);
                    return Err(error);
                }
                self.page = page;
                self.select_first();
                self.render();
            }
            ADD => {
                self.apply_form()?;
                self.selected = None;
                self.adding = true;
                self.render();
                match &self.form {
                    Some(Form::Rule(form)) => {
                        self.window.makeFirstResponder(Some(&form.domain));
                    }
                    Some(Form::Target(form)) => {
                        self.window.makeFirstResponder(Some(&form.name));
                    }
                    _ => {}
                }
            }
            APPLY => {
                if self.form_changed() {
                    self.apply_form()?;
                    self.render();
                    self.notice("Draft updated. Save Changes to apply it.", false);
                }
            }
            CANCEL => {
                if self.adding {
                    self.select_first();
                }
                self.render();
            }
            DELETE => {
                if self.adding {
                    self.select_first();
                } else if let (Some(index), Ok(draft)) = (self.selected, &mut self.draft) {
                    match self.page {
                        Page::Rules => draft.remove_rule(index),
                        Page::Targets => {
                            let name = draft
                                .targets()
                                .keys()
                                .nth(index)
                                .cloned()
                                .expect("selected target");
                            draft.remove_target(&name)?;
                        }
                        Page::Preview => return Ok(()),
                    }
                    self.select_first();
                }
                self.render();
            }
            UP | DOWN => {
                self.apply_form()?;
                if let (Some(index), Ok(draft)) = (self.selected, &mut self.draft) {
                    let other = if tag == UP {
                        index.checked_sub(1)
                    } else {
                        Some(index + 1)
                    };
                    if let Some(other) = other.filter(|&other| other < draft.rules().len()) {
                        draft.swap_rules(index, other);
                        self.selected = Some(other);
                    }
                }
                self.render();
            }
            FALLBACK => {
                let (Some(popup), Ok(draft)) = (&self.fallback, &self.draft) else {
                    return Ok(());
                };
                let names: Vec<_> = draft.targets().keys().cloned().collect();
                let picked = selection(popup, &names);
                let previous = names.iter().position(|name| name == draft.fallback());
                let old_target = self.selected_target(draft);
                if let Err(error) = self.apply_form() {
                    if let (Some(popup), Some(previous)) = (&self.fallback, previous) {
                        popup.selectItemAtIndex(previous as isize);
                    }
                    return Err(error);
                }
                let picked = if picked.is_some() && picked == old_target {
                    self.draft
                        .as_ref()
                        .ok()
                        .and_then(|draft| self.selected_target(draft))
                } else {
                    picked
                };
                if let (Some(name), Ok(draft)) = (picked, &mut self.draft) {
                    draft.set_fallback(name);
                }
                self.render();
            }
            BROWSER => {
                if let Some(Form::Target(form)) = &self.form {
                    let selected = form.browsers.indexOfSelectedItem() - 1;
                    if let Some((_, id)) = self.browsers.get(selected as usize) {
                        form.bundle.setStringValue(&NSString::from_str(id));
                        form.update_context();
                    }
                    form.browsers.selectItemAtIndex(0);
                }
            }
            CHOOSE_APP => self.choose_app(),
            PREVIEW => self.preview()?,
            SAVE => {
                let had_form_changes = self.form_changed();
                self.apply_form()?;
                if had_form_changes {
                    self.render();
                }
                let Ok(draft) = &mut self.draft else {
                    return Ok(());
                };
                if !draft.is_dirty() && !draft.is_new() {
                    self.notice("Configuration is up to date.", false);
                    return Ok(());
                }
                store.save_draft(draft)?;
                self.notice("Saved and applied", false);
            }
            _ => {}
        }
        Ok(())
    }

    fn choose_app(&self) {
        let panel = NSOpenPanel::openPanel(self.window.mtm());
        panel.setCanChooseDirectories(false);
        panel.setCanChooseFiles(true);
        panel.setTreatsFilePackagesAsDirectories(false);
        panel.setAllowsMultipleSelection(false);
        panel.setTitle(Some(&NSString::from_str("Choose an Application")));
        panel.setDirectoryURL(Some(&NSURL::fileURLWithPath(&NSString::from_str(
            "/Applications",
        ))));
        #[allow(deprecated)]
        panel.setAllowedFileTypes(Some(&NSArray::from_retained_slice(&[NSString::from_str(
            "app",
        )])));
        let selected_panel = panel.clone();
        let sender = self.handler.ivars().sender.clone();
        let completion = RcBlock::new(move |response: NSModalResponse| {
            if response == objc2_app_kit::NSModalResponseOK {
                let id = selected_panel
                    .URL()
                    .and_then(|url| NSBundle::bundleWithURL(&url))
                    .and_then(|bundle| bundle.bundleIdentifier())
                    .map(|id| id.to_string());
                let _ = sender.try_send(Event::Configuration(EditorCommand::AppChosen(id)));
            }
        });
        panel.beginSheetModalForWindow_completionHandler(&self.window, &completion);
    }

    fn preview(&self) -> Result<()> {
        if let (Ok(draft), Some(Form::Preview(form))) = (&self.draft, &self.form) {
            form.clear_route();
            let url = text_value(&form.url);
            ensure!(!url.is_empty(), "Enter an HTTP or HTTPS link to test.");
            let source = optional(&form.source);
            let request = Request::parse(&url, source.as_deref())?;
            let router = draft.router()?;
            let decision = router.route(&request);
            let matched = decision.rule_name.unwrap_or("Fallback");
            form.show_route(
                &format!("{matched} → {}", decision.target_name),
                &describe_target(
                    &decision.target.bundle_id,
                    decision.target.profile.as_deref(),
                    decision.target.incognito,
                ),
            );
            self.notice("", false);
        }
        Ok(())
    }

    fn render(&mut self) {
        let mtm = self.window.mtm();
        let root = NSView::new(mtm);
        root.setFrame(rect(0., 0., WIDTH, HEIGHT));
        if self.blur {
            let material =
                NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), root.bounds());
            material.setMaterial(NSVisualEffectMaterial::HUDWindow);
            material.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
            material.setState(NSVisualEffectState::Active);
            root.addSubview(&material);
        }
        let ui = Controls {
            root: &root,
            handler: &self.handler,
            mtm,
        };
        if self.blur {
            ui.glass([0., 0., WIDTH, HEIGHT], 0., false);
        }
        let path = self.path.display().to_string();
        let path_label = ui.muted(&path, 436., 26., WIDTH - 436. - EDGE);
        path_label.setAlignment(NSTextAlignment::Right);
        path_label.setLineBreakMode(NSLineBreakMode::ByTruncatingHead);
        path_label.setToolTip(Some(&NSString::from_str(&path)));
        path_label.setSelectable(true);
        ui.divider(556.);
        self.form = None;
        self.table = None;
        self.tabs = None;
        self.fallback = None;

        let mut initial_notice = String::new();
        let mut error_notice = false;
        if let Ok(draft) = &self.draft {
            let tabs = NSSegmentedControl::new(mtm);
            tabs.setSegmentCount(3);
            tabs.setSelectedSegmentBezelColor(Some(&accent()));
            for (index, title) in ["Rules", "Browser Targets", "Test a Link"]
                .into_iter()
                .enumerate()
            {
                tabs.setLabel_forSegment(&NSString::from_str(title), index as isize);
                tabs.setWidth_forSegment(124., index as isize);
            }
            tabs.setSelectedSegment(self.page.index() as isize);
            self.handler.bind(&tabs, TABS);
            ui.place(&tabs, EDGE, 20., 376., 32.);
            self.tabs = Some(tabs);

            ui.glass([EDGE, PANE_TOP, LIST_WIDTH, PANE_HEIGHT], 18., false);
            ui.glass(
                [INSPECTOR_LEFT, PANE_TOP, INSPECTOR_WIDTH, PANE_HEIGHT],
                18.,
                true,
            );
            match self.page {
                Page::Rules => {
                    ui.heading("Routing rules", LIST_X, 100., LIST_CONTENT);
                    ui.muted("First match wins", LIST_X, 130., LIST_CONTENT);
                    let rows = draft
                        .rules()
                        .iter()
                        .enumerate()
                        .map(|(index, rule)| {
                            let name = rule.name.clone().unwrap_or_else(|| rule_summary(rule));
                            vec![(index + 1).to_string(), name, rule.target.clone()]
                        })
                        .collect();
                    self.table = Some(ui.table(
                        rows,
                        &[("#", 24.), ("Rule", 124.), ("Open in", 124.)],
                        [LIST_X, 158., LIST_CONTENT, 266.],
                    ));
                    let add = ui.button("Add Rule", ADD, LIST_X, 438., 104.);
                    let help = NSString::from_str(
                        "Enter a domain, URL pattern, or source app to match. Choose a browser target under Open in, then click Save Changes.",
                    );
                    add.setToolTip(Some(&help));
                    add.setAccessibilityHelp(Some(&help));
                    ui.button("Delete", DELETE, LIST_X + 112., 438., 76.)
                        .setEnabled(self.selected.is_some());
                    ui.button("Move Up", UP, LIST_X, 482., 104.)
                        .setEnabled(self.selected.is_some_and(|index| index > 0));
                    ui.button("Move Down", DOWN, LIST_X + 112., 482., 112.)
                        .setEnabled(
                            self.selected
                                .is_some_and(|index| index + 1 < draft.rules().len()),
                        );
                    let rule = self.selected.and_then(|row| draft.rules().get(row));
                    if self.adding || rule.is_some() {
                        self.form = Some(Form::Rule(ui.rule_form(draft, rule)));
                    } else {
                        ui.heading("No rules yet", FORM_X, 100., FORM_CONTENT);
                        ui.muted(
                            &format!("Unmatched links open in {}.", draft.fallback()),
                            FORM_X,
                            132.,
                            FORM_CONTENT,
                        );
                    }
                }
                Page::Targets => {
                    ui.heading("Browser targets", LIST_X, 100., LIST_CONTENT);
                    ui.label("Fallback browser", LIST_X, 136., LIST_CONTENT);
                    let names: Vec<_> = draft.targets().keys().cloned().collect();
                    let fallback = ui.popup(
                        "Fallback browser",
                        &names,
                        names.iter().position(|name| name == draft.fallback()),
                        [LIST_X, 156., LIST_CONTENT],
                    );
                    self.handler.bind(&fallback, FALLBACK);
                    self.fallback = Some(fallback);
                    let rows = draft
                        .targets()
                        .iter()
                        .map(|(name, target)| vec![name.clone(), target.bundle_id.clone()])
                        .collect();
                    self.table = Some(ui.table(
                        rows,
                        &[("Target", 120.), ("Browser", 158.)],
                        [LIST_X, 196., LIST_CONTENT, 266.],
                    ));
                    let add = ui.button("Add Target", ADD, LIST_X, 482., 104.);
                    let help = NSString::from_str(
                        "Name the target and choose an installed browser. For Chrome, you can also enter a profile directory or turn on incognito. Then click Save Changes.",
                    );
                    add.setToolTip(Some(&help));
                    add.setAccessibilityHelp(Some(&help));
                    ui.button("Delete", DELETE, LIST_X + 112., 482., 76.)
                        .setEnabled(self.selected.is_some());
                    let target = self.selected_target(draft);
                    if self.adding || target.is_some() {
                        self.form = Some(Form::Target(ui.target_form(
                            draft,
                            target.as_deref(),
                            &self.browsers,
                        )));
                    }
                }
                Page::Preview => {
                    ui.heading("Test a link", LIST_X, 100., LIST_CONTENT);
                    ui.muted(
                        "Checks the draft rules without opening the link.",
                        LIST_X,
                        130.,
                        LIST_CONTENT,
                    );
                    let url = ui.field(
                        "Link URL",
                        "https://example.com",
                        "",
                        [LIST_X, 166., LIST_CONTENT],
                    );
                    let source = ui.field(
                        "Source app",
                        "Optional bundle ID",
                        "",
                        [LIST_X, 230., LIST_CONTENT],
                    );
                    ui.button("Choose App…", CHOOSE_APP, LIST_X, 288., 124.);
                    ui.primary("Test Link", PREVIEW, LIST_X, 342., 112.);

                    ui.muted("Route preview", FORM_X, 104., FORM_CONTENT);
                    let headline =
                        NSTextField::wrappingLabelWithString(&NSString::from_str(""), mtm);
                    // SAFETY: This AppKit constant is initialized and immutable.
                    headline.setFont(Some(&NSFont::systemFontOfSize_weight(22., unsafe {
                        NSFontWeightSemibold
                    })));
                    headline.setSelectable(true);
                    ui.place(&headline, FORM_X, 180., FORM_CONTENT, 96.);
                    let context =
                        NSTextField::wrappingLabelWithString(&NSString::from_str(""), mtm);
                    context.setTextColor(Some(&NSColor::secondaryLabelColor()));
                    context.setSelectable(true);
                    ui.place(&context, FORM_X, 280., FORM_CONTENT, 112.);
                    let form = PreviewForm {
                        url,
                        source,
                        headline,
                        context,
                    };
                    form.clear_route();
                    self.form = Some(Form::Preview(form));
                }
            }
            if draft.is_new() {
                initial_notice =
                    "Save Changes to create this configuration. Safari is the starting fallback."
                        .into();
            }
        } else if let Err(error) = &self.draft {
            ui.glass([EDGE, PANE_TOP, BODY, PANE_HEIGHT], 18., false);
            ui.heading("Configuration needs attention", LIST_X, 104., BODY - 32.);
            let explanation = NSTextField::wrappingLabelWithString(
                &NSString::from_str(
                    "Open the TOML file, fix the error, then choose Reload from Disk. Tern continues using its last valid configuration or Safari.",
                ),
                mtm,
            );
            ui.place(&explanation, LIST_X, 140., BODY - 32., 48.);
            initial_notice = format!("{error:#}");
            error_notice = true;
        }

        let note_top = if error_notice { 204. } else { 522. };
        let message = NSTextField::wrappingLabelWithString(&NSString::from_str(""), mtm);
        message.setSelectable(true);
        ui.place(
            &message,
            if error_notice { LIST_X } else { EDGE },
            note_top,
            if error_notice { BODY - 32. } else { BODY },
            if error_notice { 302. } else { 34. },
        );

        ui.button("Open TOML in Editor…", OPEN_TOML, EDGE, FOOTER, 160.);
        ui.button("Reload from Disk", RELOAD, 192., FOOTER, 136.);
        let discard = ui.button("Discard Changes", DISCARD, 516., FOOTER, 128.);
        let close = ui.button("Close", CLOSE, 652., FOOTER, 68.);
        close.setKeyEquivalent(&NSString::from_str("w"));
        close.setKeyEquivalentModifierMask(NSEventModifierFlags::Command);
        let save = ui.primary("Save Changes", SAVE, 728., FOOTER, 136.);
        save.setKeyEquivalent(&NSString::from_str("s"));
        save.setKeyEquivalentModifierMask(NSEventModifierFlags::Command);
        self.discard = Some(discard);
        self.save = Some(save);

        self.window.setContentView(Some(&root));
        self.window.recalculateKeyViewLoop();
        self.message = Some(message);
        self.notice(&initial_notice, error_notice);
        self.highlight_selection();
        self.update_edit_state();
    }

    fn highlight_selection(&self) {
        if let Some(table) = &self.table {
            self.handler.ivars().rebuilding.set(true);
            if let Some(index) = self.selected {
                table.selectRowIndexes_byExtendingSelection(
                    &NSIndexSet::indexSetWithIndex(index),
                    false,
                );
                table.scrollRowToVisible(index as isize);
            } else {
                table.selectRowIndexes_byExtendingSelection(&NSIndexSet::indexSet(), false);
            }
            self.handler.ivars().rebuilding.set(false);
        }
    }
}

struct Controls<'a> {
    root: &'a NSView,
    handler: &'a EditorHandler,
    mtm: MainThreadMarker,
}

impl Controls<'_> {
    fn place(&self, view: &NSView, x: f64, top: f64, width: f64, height: f64) {
        view.setFrame(rect(x, top, width, height));
        self.root.addSubview(view);
    }

    fn label(&self, text: &str, x: f64, top: f64, width: f64) -> Retained<NSTextField> {
        let label = NSTextField::labelWithString(&NSString::from_str(text), self.mtm);
        self.place(&label, x, top, width, 20.);
        label
    }

    fn muted(&self, text: &str, x: f64, top: f64, width: f64) -> Retained<NSTextField> {
        let label = self.label(text, x, top, width);
        label.setTextColor(Some(&NSColor::secondaryLabelColor()));
        label.setFont(Some(&NSFont::systemFontOfSize(12.)));
        label
    }

    fn divider(&self, top: f64) {
        let separator = NSBox::new(self.mtm);
        separator.setBoxType(NSBoxType::Separator);
        self.place(&separator, 24., top, BODY, 1.);
    }

    fn glass(&self, bounds: [f64; 4], radius: f64, emphasized: bool) {
        let [x, top, width, height] = bounds;
        let panel = NSBox::new(self.mtm);
        panel.setBoxType(NSBoxType::Custom);
        panel.setTitlePosition(NSTitlePosition::NoTitle);
        let fill = if radius == 0. {
            (0.035, 0.105, 0.086, 0.76)
        } else if emphasized {
            (0.22, 0.39, 0.34, 0.40)
        } else {
            (0.19, 0.31, 0.27, 0.42)
        };
        panel.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
            fill.0, fill.1, fill.2, fill.3,
        ));
        panel.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.66, 0.89, 0.82, 0.24,
        ));
        panel.setBorderWidth(if radius == 0. { 0. } else { 1. });
        panel.setCornerRadius(radius);
        self.place(&panel, x, top, width, height);
    }

    fn heading(&self, text: &str, x: f64, top: f64, width: f64) {
        let label = self.label(text, x, top, width);
        // SAFETY: This AppKit constant is initialized and immutable.
        label.setFont(Some(&NSFont::systemFontOfSize_weight(16., unsafe {
            NSFontWeightSemibold
        })));
    }

    fn field(
        &self,
        label: &str,
        placeholder: &str,
        value: &str,
        bounds: [f64; 3],
    ) -> Retained<NSTextField> {
        let [x, top, width] = bounds;
        self.label(label, x, top, width);
        let field = NSTextField::textFieldWithString(&NSString::from_str(value), self.mtm);
        field.setPlaceholderString(Some(&NSString::from_str(placeholder)));
        field.setAccessibilityLabel(Some(&NSString::from_str(label)));
        // SAFETY: The editor retains this weak delegate for the life of the field.
        unsafe {
            field.setDelegate(Some(ProtocolObject::from_ref(self.handler)));
        }
        self.place(&field, x, top + 21., width, 24.);
        field
    }

    fn button(&self, title: &str, tag: isize, x: f64, top: f64, width: f64) -> Retained<NSButton> {
        let button = NSButton::new(self.mtm);
        button.setTitle(&NSString::from_str(title));
        button.setBezelStyle(NSBezelStyle::Push);
        self.handler.bind(&button, tag);
        self.place(&button, x, top, width, 30.);
        button
    }

    fn primary(&self, title: &str, tag: isize, x: f64, top: f64, width: f64) -> Retained<NSButton> {
        let button = self.button(title, tag, x, top, width);
        button.setBezelColor(Some(&accent()));
        button
    }

    fn check(
        &self,
        title: &str,
        checked: bool,
        x: f64,
        top: f64,
        width: f64,
    ) -> Retained<NSButton> {
        let button = NSButton::new(self.mtm);
        button.setButtonType(NSButtonType::Switch);
        button.setTitle(&NSString::from_str(title));
        button.setState(isize::from(checked));
        self.handler.bind(&button, FORM_CHANGED);
        self.place(&button, x, top, width, 24.);
        button
    }

    fn popup(
        &self,
        label: &str,
        titles: &[String],
        selected: Option<usize>,
        bounds: [f64; 3],
    ) -> Retained<NSPopUpButton> {
        let [x, top, width] = bounds;
        let popup = NSPopUpButton::initWithFrame_pullsDown(
            NSPopUpButton::alloc(self.mtm),
            rect(x, top, width, 27.),
            false,
        );
        popup.setAccessibilityLabel(Some(&NSString::from_str(label)));
        for title in titles {
            popup.addItemWithTitle(&NSString::from_str(title));
        }
        popup.selectItemAtIndex(selected.map_or(-1, |index| index as isize));
        self.root.addSubview(&popup);
        popup
    }

    fn table(
        &self,
        rows: Vec<Vec<String>>,
        columns: &[(&str, f64)],
        bounds: [f64; 4],
    ) -> Retained<NSTableView> {
        let table = NSTableView::new(self.mtm);
        table.setColumnAutoresizingStyle(NSTableViewColumnAutoresizingStyle::NoColumnAutoresizing);
        table.setUsesAlternatingRowBackgroundColors(false);
        table.setBackgroundColor(&NSColor::clearColor());
        table.setAllowsColumnReordering(false);
        table.setAllowsColumnResizing(false);
        table.setRowHeight(30.);
        table.setIntercellSpacing(NSSize::new(6., 2.));
        for (index, (title, width)) in columns.iter().enumerate() {
            let column = NSTableColumn::initWithIdentifier(
                NSTableColumn::alloc(self.mtm),
                &NSString::from_str(&index.to_string()),
            );
            column.setTitle(&NSString::from_str(title));
            column.setWidth(*width);
            column.setEditable(false);
            table.addTableColumn(&column);
        }
        *self.handler.ivars().rows.borrow_mut() = rows;
        // SAFETY: AppKit stores weak delegate/data-source references. The
        // editor retains the handler for at least as long as the table.
        unsafe {
            table.setDataSource(Some(ProtocolObject::from_ref(self.handler)));
            table.setDelegate(Some(ProtocolObject::from_ref(self.handler)));
        }
        let scroll = NSScrollView::new(self.mtm);
        scroll.setBorderType(NSBorderType::NoBorder);
        scroll.setDrawsBackground(false);
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        scroll.setDocumentView(Some(&table));
        let [x, top, width, height] = bounds;
        self.place(&scroll, x, top, width, height);
        table.reloadData();
        table
    }

    fn rule_form(&self, draft: &ConfigDraft, rule: Option<&RuleConfig>) -> RuleForm {
        self.heading(
            if rule.is_some() {
                "Edit Rule"
            } else {
                "New Rule"
            },
            FORM_X,
            100.,
            FORM_CONTENT,
        );
        self.muted(
            "All conditions in a rule must match",
            FORM_X,
            130.,
            FORM_CONTENT,
        );
        let name = self.field(
            "Name",
            "Optional",
            rule.and_then(|r| r.name.as_deref()).unwrap_or(""),
            [FORM_X, 160., FORM_CONTENT],
        );
        let domain = self.field(
            "Domain",
            "example.com",
            rule.and_then(|r| r.host.as_deref()).unwrap_or(""),
            [FORM_X, 220., 284.],
        );
        let pattern = self.field(
            "URL pattern",
            "Optional, e.g. https://example.com/*",
            rule.and_then(|r| r.url_pattern.as_deref()).unwrap_or(""),
            [FORM_X, 280., FORM_CONTENT],
        );
        pattern.setToolTip(Some(&NSString::from_str("Matches the full URL. * matches any sequence, ? matches one character, and a backslash escapes the next character.")));
        let subdomains = self.check(
            "Include subdomains",
            rule.is_some_and(|r| r.include_subdomains),
            FORM_X + 300.,
            240.,
            164.,
        );
        let source = self.field(
            "Source app",
            "Optional bundle ID",
            rule.and_then(|r| r.source_app.as_deref()).unwrap_or(""),
            [FORM_X, 340., 316.],
        );
        self.button("Choose App…", CHOOSE_APP, FORM_X + 324., 358., 140.);
        let destinations: Vec<_> = draft.targets().keys().cloned().collect();
        let selected = rule.map_or(draft.fallback(), |r| &r.target);
        self.label("Open in", FORM_X, 400., FORM_CONTENT);
        let destination = self.popup(
            "Destination browser",
            &destinations,
            destinations.iter().position(|name| name == selected),
            [FORM_X, 420., FORM_CONTENT],
        );
        self.button("Apply to Draft", APPLY, FORM_X + 340., 482., 124.);
        self.button("Cancel Edit", CANCEL, FORM_X + 232., 482., 100.);
        self.handler.bind(&destination, FORM_CHANGED);
        RuleForm {
            name,
            domain,
            subdomains,
            pattern,
            source,
            destination,
            destinations,
        }
    }

    fn target_form(
        &self,
        draft: &ConfigDraft,
        name: Option<&str>,
        browsers: &[(String, String)],
    ) -> TargetForm {
        let target = name.and_then(|name| draft.targets().get(name));
        self.heading(
            if target.is_some() {
                "Edit Browser Target"
            } else {
                "New Browser Target"
            },
            FORM_X,
            100.,
            FORM_CONTENT,
        );
        let name = self.field(
            "Target name",
            "e.g. Work Chrome",
            name.unwrap_or(""),
            [FORM_X, 142., FORM_CONTENT],
        );
        let bundle = self.field(
            "Browser bundle ID",
            "com.apple.Safari",
            target.map_or("", |target| &target.bundle_id),
            [FORM_X, 208., FORM_CONTENT],
        );
        let mut titles = vec!["Choose an installed browser…".into()];
        titles.extend(browsers.iter().map(|(title, _)| title.clone()));
        let browsers = self.popup("Installed browsers", &titles, Some(0), [FORM_X, 268., 316.]);
        self.handler.bind(&browsers, BROWSER);
        self.button("Choose App…", CHOOSE_APP, FORM_X + 324., 266., 140.);
        let profile_label = self.label("Chrome profile directory", FORM_X, 336., 284.);
        let profile = NSTextField::textFieldWithString(
            &NSString::from_str(
                target
                    .and_then(|target| target.profile.as_deref())
                    .unwrap_or(""),
            ),
            self.mtm,
        );
        profile.setPlaceholderString(Some(&NSString::from_str("Optional, e.g. Profile 1")));
        profile.setAccessibilityLabel(Some(&NSString::from_str("Chrome profile directory")));
        profile.setToolTip(Some(&NSString::from_str(
            "Use the directory name shown in Chrome under chrome://version → Profile Path.",
        )));
        // SAFETY: The editor retains this weak delegate for the life of the field.
        unsafe {
            profile.setDelegate(Some(ProtocolObject::from_ref(self.handler)));
        }
        self.place(&profile, FORM_X, 357., 284., 24.);
        let private = self.check(
            "Open in incognito",
            target.is_some_and(|target| target.incognito),
            FORM_X + 300.,
            356.,
            164.,
        );
        self.button("Apply to Draft", APPLY, FORM_X + 340., 482., 124.);
        self.button("Cancel Edit", CANCEL, FORM_X + 232., 482., 100.);
        let form = TargetForm {
            name,
            bundle,
            profile_label,
            profile,
            private,
            browsers,
        };
        form.update_context();
        form
    }
}

fn accent() -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(0.14, 0.43, 0.35, 1.)
}

fn rect(x: f64, top: f64, width: f64, height: f64) -> NSRect {
    NSRect::new(
        NSPoint::new(x, HEIGHT - top - height),
        NSSize::new(width, height),
    )
}

fn text_value(field: &NSTextField) -> String {
    field
        .currentEditor()
        .map(|editor| editor.string())
        .unwrap_or_else(|| field.stringValue())
        .to_string()
}

fn optional(field: &NSTextField) -> Option<String> {
    let raw = text_value(field);
    (!raw.is_empty()).then_some(raw)
}

fn selection(popup: &NSPopUpButton, names: &[String]) -> Option<String> {
    names.get(popup.indexOfSelectedItem() as usize).cloned()
}

fn rule_summary(rule: &RuleConfig) -> String {
    let mut conditions = Vec::new();
    if let Some(host) = &rule.host {
        conditions.push(if rule.include_subdomains {
            format!("{host} and subdomains")
        } else {
            host.clone()
        });
    }
    if let Some(pattern) = &rule.url_pattern {
        conditions.push(pattern.clone());
    }
    if let Some(app) = &rule.source_app {
        conditions.push(format!("From {app}"));
    }
    conditions.join(" · ")
}

fn describe_target(bundle_id: &str, profile: Option<&str>, incognito: bool) -> String {
    let mut description = bundle_id.to_owned();
    if let Some(profile) = profile {
        description.push_str(&format!(" · Profile: {profile}"));
    }
    if incognito {
        description.push_str(" · Incognito");
    }
    description
}

fn installed_browsers() -> Vec<(String, String)> {
    let workspace = NSWorkspace::sharedWorkspace();
    let mut browsers = std::collections::BTreeMap::new();
    for scheme in ["http", "https"] {
        let Some(url) =
            NSURL::URLWithString(&NSString::from_str(&format!("{scheme}://example.com")))
        else {
            continue;
        };
        for app_url in workspace.URLsForApplicationsToOpenURL(&url).iter() {
            let Some(id) =
                NSBundle::bundleWithURL(&app_url).and_then(|bundle| bundle.bundleIdentifier())
            else {
                continue;
            };
            let id = id.to_string();
            if id.eq_ignore_ascii_case(APP_ID) {
                continue;
            }
            let name = app_url.lastPathComponent().map_or_else(
                || id.clone(),
                |name| name.to_string().trim_end_matches(".app").to_owned(),
            );
            browsers
                .entry(id.clone())
                .or_insert_with(|| format!("{name} ({id})"));
        }
    }
    let mut browsers: Vec<_> = browsers
        .into_iter()
        .map(|(id, title)| (title, id))
        .collect();
    browsers.sort();
    browsers
}
