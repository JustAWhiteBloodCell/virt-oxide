//! Connect to Host, VMware's "Connect to Server": pick this computer or a
//! remote host over SSH, see the libvirt URI being built, test it, connect.
//!
//! The dialog never talks to libvirt. Test and Connect are events; the main
//! window runs the test on a worker thread and reports back with
//! [`ConnectDialog::set_test_status`].

use crate::widgets::TabStop as _;
use gpui::{
    ClickEvent, Context, Entity, EventEmitter, FontWeight, SharedString, Subscription, Window, div,
    prelude::*, px,
};
use gpui_component::input::{InputEvent, InputState};
use vo_core::connection::{Driver, HostForm, Transport};

use crate::theme::{Theme, UI_FONT, text_sm, text_xs};
use crate::widgets::{button, mono, primary_button};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectEvent {
    Test(String),
    Connect(String),
    Close,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum TestStatus {
    #[default]
    NotRun,
    Testing,
    Ok(String),
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    User,
    Host,
    Port,
    Key,
}

const FIELDS: [Field; 4] = [Field::Host, Field::User, Field::Port, Field::Key];

impl Field {
    fn slug(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Host => "host",
            Self::Port => "port",
            Self::Key => "key",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::User => "User",
            Self::Host => "Host",
            Self::Port => "SSH port",
            Self::Key => "SSH key",
        }
    }

    fn placeholder(self) -> &'static str {
        match self {
            Self::User => "from ~/.ssh/config, or your user name",
            Self::Host => "homelab.lan or 192.168.1.20",
            Self::Port => "22",
            Self::Key => "ssh-agent, or a path such as ~/.ssh/id_ed25519",
        }
    }
}

pub struct ConnectDialog {
    theme: Theme,
    form: HostForm,
    /// Text the port field holds, so "ssh" can be reported instead of lost.
    port_text: String,
    inputs: Vec<(Field, Entity<InputState>)>,
    status: TestStatus,
    _subs: Vec<Subscription>,
}

impl EventEmitter<ConnectEvent> for ConnectDialog {}

impl ConnectDialog {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut inputs = Vec::new();
        let mut subs = Vec::new();
        for field in FIELDS {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(field.placeholder()));
            subs.push(
                cx.subscribe_in(&input, window, move |this, input, ev, _, cx| {
                    if matches!(ev, InputEvent::Change) {
                        let text = input.read(cx).value().to_string();
                        this.store(field, text, cx);
                    }
                }),
            );
            inputs.push((field, input));
        }
        Self {
            theme: Theme::dark(),
            form: HostForm::default(),
            port_text: String::new(),
            inputs,
            status: TestStatus::NotRun,
            _subs: subs,
        }
    }

    /// Prefills the form from a saved URI (Edit host).
    pub fn with_uri(mut self, uri: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        if let Some(form) = HostForm::from_uri(uri) {
            self.set_driver(form.driver, cx);
            self.set_transport(form.transport, cx);
            self.set_field(Field::User, &form.user, window, cx);
            self.set_field(Field::Host, &form.host, window, cx);
            let port = form.port.map(|p| p.to_string()).unwrap_or_default();
            self.set_field(Field::Port, &port, window, cx);
            self.set_field(
                Field::Key,
                form.keyfile.as_deref().unwrap_or(""),
                window,
                cx,
            );
        }
        self
    }

    /// QEMU/KVM or bhyve. bhyve has no per-user session, so picking it
    /// moves a local session choice to the system instance.
    pub fn set_driver(&mut self, driver: Driver, cx: &mut Context<Self>) {
        self.form.driver = driver;
        if driver == Driver::Bhyve {
            self.form.session = false;
            if self.form.transport == Transport::LocalSession {
                self.form.transport = Transport::LocalSystem;
            }
        }
        self.status = TestStatus::NotRun;
        cx.notify();
    }

    pub fn set_transport(&mut self, t: Transport, cx: &mut Context<Self>) {
        self.form.transport = t;
        self.status = TestStatus::NotRun;
        cx.notify();
    }

    /// Sets a field's text as if typed.
    pub fn set_field(
        &mut self,
        field: Field,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((_, input)) = self.inputs.iter().find(|(f, _)| *f == field) {
            input.update(cx, |i, cx| i.set_value(text.to_owned(), window, cx));
        }
        self.store(field, text.to_owned(), cx);
    }

    fn store(&mut self, field: Field, text: String, cx: &mut Context<Self>) {
        let text = text.trim().to_owned();
        match field {
            Field::User => self.form.user = text,
            Field::Host => self.form.host = text,
            Field::Key => self.form.keyfile = (!text.is_empty()).then_some(text),
            Field::Port => self.port_text = text,
        }
        self.status = TestStatus::NotRun;
        cx.notify();
    }

    /// The URI the form describes, or what is wrong with it.
    pub fn uri(&self) -> Result<String, String> {
        let mut form = self.form.clone();
        if self.form.transport == Transport::Ssh && !self.port_text.is_empty() {
            match self.port_text.parse::<u16>() {
                Ok(p) => form.port = Some(p),
                Err(_) => return Err("The port must be a number between 1 and 65535".into()),
            }
        }
        form.uri().map_err(|e| e.to_string())
    }

    pub fn test_status(&self) -> &TestStatus {
        &self.status
    }

    pub fn set_test_status(&mut self, status: TestStatus, cx: &mut Context<Self>) {
        self.status = status;
        cx.notify();
    }

    fn test(&mut self, cx: &mut Context<Self>) {
        if let Ok(uri) = self.uri() {
            self.status = TestStatus::Testing;
            cx.emit(ConnectEvent::Test(uri));
            cx.notify();
        }
    }

    fn connect(&mut self, cx: &mut Context<Self>) {
        if let Ok(uri) = self.uri() {
            cx.emit(ConnectEvent::Connect(uri));
        }
    }

    fn transport_option(
        &self,
        id: &'static str,
        label: &'static str,
        hint: impl Into<SharedString>,
        t: Transport,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let th = self.theme;
        let on = self.form.transport == t;
        div()
            .id(id)
            .debug_selector(move || id.to_owned())
            .flex_1()
            .px(px(12.))
            .py(px(10.))
            .rounded(px(8.))
            .border_1()
            .border_color(if on { th.accent } else { th.border_strong })
            .when(on, |d| d.bg(th.selection))
            .when(!on, |d| d.hover(|d| d.bg(th.border)))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(label))
            .child(
                div()
                    .text_size(text_xs())
                    .text_color(th.text_muted)
                    .child(hint.into()),
            )
            .tab_ring()
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_transport(t, cx)))
    }

    fn driver_option(
        &self,
        id: &'static str,
        driver: Driver,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let th = self.theme;
        let on = self.form.driver == driver;
        div()
            .id(id)
            .debug_selector(move || id.to_owned())
            .px(px(12.))
            .h(px(28.))
            .flex()
            .items_center()
            .rounded(px(6.))
            .border_1()
            .border_color(if on { th.accent } else { th.border_strong })
            .when(on, |d| d.bg(th.selection))
            .when(!on, |d| d.hover(|d| d.bg(th.border)))
            .child(match driver {
                Driver::Qemu => "QEMU/KVM (Linux)",
                Driver::Bhyve => "bhyve (FreeBSD)",
            })
            .tab_ring()
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_driver(driver, cx)))
    }

    fn field_row(&self, field: Field, input: &Entity<InputState>) -> impl IntoElement {
        let t = self.theme;
        let id = format!("field-{}", field.slug());
        let sel = id.clone();
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(
                div()
                    .w(px(90.))
                    .flex_none()
                    .text_color(t.text_muted)
                    .child(field.label()),
            )
            .child(
                div()
                    .id(SharedString::from(id))
                    .debug_selector(move || sel.clone())
                    .flex_1()
                    .h(px(32.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .rounded(px(6.))
                    .bg(t.bg_sunken)
                    .border_1()
                    .border_color(t.border_strong)
                    .child(input.clone()),
            )
    }

    fn status_box(&self) -> Option<impl IntoElement> {
        let t = &self.theme;
        let (bg, border, color, text) = match &self.status {
            TestStatus::NotRun => return None,
            TestStatus::Testing => (
                t.panel,
                t.border,
                t.text_muted,
                "Testing the connection…".to_owned(),
            ),
            TestStatus::Ok(s) => (t.panel, t.ok, t.ok, format!("✓ {s}")),
            TestStatus::Failed(s) => (t.warn_bg, t.warn_border, t.warn_text, s.clone()),
        };
        Some(
            div()
                .px(px(14.))
                .py(px(10.))
                .rounded(px(8.))
                .bg(bg)
                .border_1()
                .border_color(border)
                .text_color(color)
                .line_height(px(19.))
                .child(text),
        )
    }
}

impl Render for ConnectDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.theme = crate::theme::active(cx);
        let t = self.theme;
        let ssh = self.form.transport == Transport::Ssh;
        let bhyve = self.form.driver == Driver::Bhyve;
        let scheme = self.form.driver.scheme();
        let uri = self.uri();
        let valid = uri.is_ok();
        let preview = match &uri {
            Ok(u) => mono(u.clone()).text_color(t.text),
            Err(e) => div().text_color(t.warn_text).child(e.clone()),
        };
        let fields: Vec<_> = self
            .inputs
            .iter()
            .map(|(f, i)| self.field_row(*f, i).into_any_element())
            .collect();
        div()
            .size_full()
            .flex()
            .flex_col()
            .rounded(px(12.))
            .bg(t.surface)
            .border_1()
            .border_color(t.border_strong)
            .overflow_hidden()
            .font_family(UI_FONT)
            .text_size(text_sm())
            .text_color(t.text)
            .child(
                div()
                    .h(px(42.))
                    .flex_none()
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .border_b_1()
                    .border_color(t.border)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Connect to a Host"),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .p(px(20.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .child(
                                div()
                                    .w(px(90.))
                                    .flex_none()
                                    .text_color(t.text_muted)
                                    .child("Hypervisor"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(px(8.))
                                    .child(self.driver_option("driver-qemu", Driver::Qemu, cx))
                                    .child(self.driver_option("driver-bhyve", Driver::Bhyve, cx)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(self.transport_option(
                                "transport-system",
                                "This computer",
                                format!("{scheme}:///system · all VMs"),
                                Transport::LocalSystem,
                                cx,
                            ))
                            .when(!bhyve, |d| {
                                d.child(self.transport_option(
                                    "transport-session",
                                    "This computer, my user",
                                    "qemu:///session · no root",
                                    Transport::LocalSession,
                                    cx,
                                ))
                            })
                            .child(self.transport_option(
                                "transport-ssh",
                                "Remote host",
                                "over SSH",
                                Transport::Ssh,
                                cx,
                            )),
                    )
                    .when(ssh, |d| {
                        d.children(fields).child(
                            div()
                                .text_size(text_xs())
                                .text_color(t.text_muted)
                                .line_height(px(17.))
                                .child(
                                    "virt-oxide uses your ssh setup: ~/.ssh/config, ssh-agent and known_hosts. \
                                     Remote consoles are tunnelled over the same SSH connection.",
                                ),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .child(div().w(px(90.)).flex_none().text_color(t.text_muted).child("URI"))
                            .child(preview),
                    )
                    .children(self.status_box()),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .px(px(16.))
                    .py(px(12.))
                    .border_t_1()
                    .border_color(t.border)
                    .child(
                        button(&t, "Test connection")
                            .id("connect-test")
                            .active(|s| s.opacity(0.75))
                            .debug_selector(|| "connect-test".into())
                            .when(!valid, |d| d.opacity(0.5))
                            .tab_ring().on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.test(cx))),
                    )
                    .child(div().flex_1())
                    .child(
                        button(&t, "Cancel")
                            .id("connect-cancel")
                            .active(|s| s.opacity(0.75))
                            .debug_selector(|| "connect-cancel".into())
                            .tab_ring().on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(ConnectEvent::Close))),
                    )
                    .child(
                        primary_button(&t, "Connect")
                            .id("connect-ok")
                            .active(|s| s.opacity(0.75))
                            .debug_selector(|| "connect-ok".into())
                            .when(!valid, |d| d.opacity(0.5))
                            .tab_ring().on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.connect(cx))),
                    ),
            )
    }
}
