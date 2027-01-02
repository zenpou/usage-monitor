//! Native macOS usage widget and menu bar item.
//!
//! Like its Windows counterpart it only consumes the public usage snapshot and
//! never receives credentials or provider responses.
use crate::{
    appearance::{Appearance, COLORS, OPACITY, RADII},
    chart_window::Chart,
    engine::{read, save},
    platform,
    view::{FIVE_HOURS, PAGE_ROWS, Row, WEEK, elapsed, pages, remaining, rows, until, used},
};
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject},
    sel,
};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate, NSBackingStoreType,
    NSBezierPath, NSColor, NSControlStateValueOff, NSControlStateValueOn, NSEvent,
    NSFloatingWindowLevel, NSFont, NSFontAttributeName, NSForegroundColorAttributeName, NSImage,
    NSLineBreakMode, NSMenu, NSMenuDelegate, NSMenuItem, NSMutableParagraphStyle,
    NSNormalWindowLevel, NSParagraphStyleAttributeName, NSStatusBar, NSStatusItem, NSStringDrawing,
    NSTextAlignment, NSVariableStatusItemLength, NSView, NSWindow, NSWindowCollectionBehavior,
    NSWindowDelegate, NSWindowStyleMask,
};
use objc2_foundation::{
    NSDictionary, NSNotification, NSPoint, NSRect, NSSize, NSString, NSTimer, ns_string,
};
use serde_json::{Value, json};
use std::cell::{Cell, OnceCell, RefCell};

const BASE: NSSize = NSSize::new(634., 490.);
const MIN: NSSize = NSSize::new(360., 260.);
const MAX: f64 = 4096.;
const SIZES: [(&str, NSSize); 3] = [
    ("小 480 × 370", NSSize::new(480., 370.)),
    ("標準 634 × 490", BASE),
    ("大 820 × 634", NSSize::new(820., 634.)),
];

const REFRESH: isize = 1001;
const SETTINGS: isize = 1002;
const TOGGLE: isize = 1003;
const EXIT: isize = 1004;
const PREVIOUS: isize = 1005;
const NEXT: isize = 1006;
const TOP: isize = 1010;
const AUTOSTART: isize = 1014;
const HISTORY: isize = 1015;
const LOGIN: isize = 2000;
const LOGIN_BROWSER: isize = 2100;
const ADD_CODEX: isize = 3001;
const ADD_CLAUDE: isize = 3002;
const ADD_AGY: isize = 3003;
const COLOR: isize = 4010;
const ALPHA: isize = 4020;
const RADIUS: isize = 4030;
const SIZE: isize = 4041;

fn prefs() -> Value {
    let p = read("widget.json");
    if p.is_object() { p } else { json!({}) }
}
pub fn rgb([r, g, b]: [u8; 3], alpha: f64) -> Retained<NSColor> {
    let c = |v: u8| v as f64 / 255.;
    NSColor::colorWithSRGBRed_green_blue_alpha(c(r), c(g), c(b), alpha)
}
pub fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

pub fn draw_text(s: &str, area: NSRect, size: f64, color: [u8; 3], bold: bool, right: bool) {
    let font = if bold {
        NSFont::boldSystemFontOfSize(size)
    } else {
        NSFont::systemFontOfSize(size)
    };
    let style = NSMutableParagraphStyle::new();
    style.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    if right {
        style.setAlignment(NSTextAlignment::Right);
    }
    let color = rgb(color, 1.);
    // SAFETY: each attribute key is paired with the object type AppKit documents for it.
    unsafe {
        let attributes = NSDictionary::<NSString, AnyObject>::from_slices(
            &[
                NSFontAttributeName,
                NSForegroundColorAttributeName,
                NSParagraphStyleAttributeName,
            ],
            &[font.as_ref(), color.as_ref(), style.as_ref()],
        );
        NSString::from_str(s).drawInRect_withAttributes(area, Some(&attributes));
    }
}

/// Maps the fixed 634 x 490 layout to the current size of the view.
struct Canvas {
    x: f64,
    y: f64,
}
impl Canvas {
    fn rect(&self, x: f64, y: f64, w: f64, h: f64) -> NSRect {
        rect(x * self.x, y * self.y, w * self.x, h * self.y)
    }
    fn text(&self, s: &str, (x, y, w): (f64, f64, f64), size: f64, color: [u8; 3], bold: bool) {
        let size = size * self.x.min(self.y);
        let area = rect(x * self.x, y * self.y, w * self.x, size * 1.6);
        draw_text(s, area, size, color, bold, false);
    }
    fn bar(&self, x: f64, y: f64, w: f64, used: Option<i64>, color: [u8; 3]) {
        rgb([50, 59, 72], 1.).setFill();
        NSBezierPath::fillRect(self.rect(x, y, w, 6.));
        if let Some(n) = used.filter(|n| (0..=100).contains(n)) {
            rgb(if n >= 90 { [255, 104, 100] } else { color }, 1.).setFill();
            NSBezierPath::fillRect(self.rect(x, y, w * n as f64 / 100., 6.));
        }
    }
}

const MUTED: [u8; 3] = [153, 170, 190];
const BRIGHT: [u8; 3] = [238, 243, 250];

fn draw(size: NSSize, rows: &[Row], page: usize) {
    let theme = Appearance::from_json(&prefs());
    let radius = theme.radius as f64;
    // Fully transparent pixels would let clicks through to the desktop.
    let alpha = (theme.opacity as f64 / 100.).max(0.05);
    rgb(theme.rgb, alpha).setFill();
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
        rect(0., 0., size.width, size.height),
        radius,
        radius,
    )
    .fill();
    let c = Canvas {
        x: size.width / BASE.width,
        y: size.height / BASE.height,
    };
    let demo = crate::DEMO.load(std::sync::atomic::Ordering::Relaxed);
    let title = if demo {
        "Usage Monitor    /    DEMO"
    } else {
        "Usage Monitor"
    };
    c.text(title, (24., 16., 580.), 22., [240, 245, 252], true);
    c.text("アカウント", (24., 51., 180.), 12., MUTED, false);
    c.text(
        "5時間  /  リセットまで",
        (224., 51., 190.),
        12.,
        MUTED,
        true,
    );
    c.text("週間  /  リセットまで", (416., 51., 190.), 12., MUTED, true);
    if rows.is_empty() {
        let help = if crate::config().is_none() {
            "accounts.json の設定を確認してください"
        } else {
            "右クリックで最初のアカウントを追加"
        };
        c.text(help, (24., 105., 580.), 16., [185, 214, 240], true);
    }
    let shown = rows.iter().skip(page * PAGE_ROWS).take(PAGE_ROWS);
    for (i, row) in shown.enumerate() {
        let y = 80. + 61. * i as f64;
        c.text(&row.name, (24., y + 2., 184.), 14., row.color(), true);
        c.text(
            &row.hint(),
            (24., y + 24., 184.),
            11.,
            [143, 157, 174],
            false,
        );
        for (x, w, limit, window) in [
            (224., 167., &row.five_hour, FIVE_HOURS),
            (416., 194., &row.seven_day, WEEK),
        ] {
            c.text(&used(limit.used), (x, y + 2., 68.), 14., BRIGHT, true);
            c.text(
                &remaining(limit.reset),
                (x + 74., y + 3., w - 74.),
                12.,
                MUTED,
                false,
            );
            c.bar(x, y + 28., w, limit.used, row.color());
            if let Some(share) = elapsed(limit.reset, window) {
                rgb([255; 3], 1.).setFill();
                NSBezierPath::fillRect(c.rect(x + (w - 2.) * share, y + 24., 2., 14.));
            }
            c.text(
                &until(limit.reset),
                (x, y + 36., w + 20.),
                11.,
                MUTED,
                false,
            );
        }
    }
    let total = pages(rows.len());
    let footer = if total > 1 {
        format!(
            "{} / {total} ページ · 右クリックで更新・設定・ログイン",
            page + 1
        )
    } else {
        "右クリックで更新・設定・アカウント追加".into()
    };
    c.text(&footer, (24., 460., 580.), 10., [126, 141, 160], false);
}

#[derive(Default)]
struct State {
    window: OnceCell<Retained<NSWindow>>,
    status: OnceCell<Retained<NSStatusItem>>,
    chart: OnceCell<Chart>,
    rows: RefCell<Vec<Row>>,
    page: Cell<usize>,
}

define_class!(
    // SAFETY: NSView has no subclassing requirements beyond main-thread use; no Drop.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "UsageMonitorView"]
    #[ivars = OnceCell<Retained<Controller>>]
    struct View;

    unsafe impl NSObjectProtocol for View {}

    impl View {
        #[unsafe(method(isFlipped))]
        fn flipped(&self) -> bool {
            true
        }
        #[unsafe(method(acceptsFirstMouse:))]
        fn first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }
        #[unsafe(method(mouseDownCanMoveWindow))]
        fn moves_window(&self) -> bool {
            true
        }
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            if let Some(c) = self.ivars().get() {
                draw(self.bounds().size, &c.ivars().rows.borrow(), c.ivars().page.get());
            }
        }
    }
);

define_class!(
    // SAFETY: NSObject has no subclassing requirements; no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "UsageMonitorController"]
    #[ivars = State]
    struct Controller;

    unsafe impl NSObjectProtocol for Controller {}

    unsafe impl NSApplicationDelegate for Controller {
        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn reopen(&self, _app: &NSApplication, _visible: bool) -> bool {
            self.set_visible(true);
            false
        }
    }

    unsafe impl NSWindowDelegate for Controller {
        #[unsafe(method(windowDidMove:))]
        fn moved(&self, _n: &NSNotification) {
            self.remember();
        }
        #[unsafe(method(windowDidEndLiveResize:))]
        fn resized(&self, _n: &NSNotification) {
            self.redraw();
            self.remember();
        }
    }

    unsafe impl NSMenuDelegate for Controller {
        #[unsafe(method(menuNeedsUpdate:))]
        fn menu_update(&self, menu: &NSMenu) {
            self.fill(menu);
        }
    }

    impl Controller {
        #[unsafe(method(tick:))]
        fn tick(&self, _timer: &NSTimer) {
            self.reload();
            if let Some(chart) = self.ivars().chart.get() {
                chart.tick();
            }
        }
        #[unsafe(method(command:))]
        fn command(&self, item: &NSMenuItem) {
            self.run(item.tag());
        }
    }
);

impl Controller {
    fn window(&self) -> &NSWindow {
        self.ivars()
            .window
            .get()
            .expect("window is created at launch")
    }
    fn redraw(&self) {
        if let Some(view) = self.window().contentView() {
            view.setNeedsDisplay(true);
        }
        self.window().invalidateShadow();
    }
    fn reload(&self) {
        let s = self.ivars();
        *s.rows.borrow_mut() = rows(&crate::snapshot());
        s.page
            .set(s.page.get().min(pages(s.rows.borrow().len()) - 1));
        self.redraw();
    }
    fn remember(&self) {
        let w = self.window();
        let f = w.frame();
        let mut p = prefs();
        p["x"] = json!(f.origin.x);
        p["y"] = json!(f.origin.y);
        p["width"] = json!(f.size.width);
        p["height"] = json!(f.size.height);
        p["topmost"] = json!(w.level() == NSFloatingWindowLevel);
        p["visible"] = json!(w.isVisible());
        let _ = save("widget.json", &p);
    }
    fn chart(&self) {
        let mtm = self.mtm();
        self.ivars().chart.get_or_init(|| Chart::new(mtm)).show();
    }
    fn set_visible(&self, on: bool) {
        if on {
            self.reload();
            self.window().orderFrontRegardless();
        } else {
            self.window().orderOut(None);
        }
        self.remember();
    }
    fn resize(&self, size: NSSize) {
        let mut f = self.window().frame();
        // Keep the top-left corner in place; AppKit measures from the bottom.
        f.origin.y += f.size.height - size.height;
        f.size = size;
        self.window().setFrame_display(f, true);
        self.remember();
    }
    fn item(&self, tag: isize, title: &str, on: bool) -> Retained<NSMenuItem> {
        // SAFETY: `command:` takes the sending menu item, and the target outlives the menu.
        unsafe {
            let item = NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(self.mtm()),
                &NSString::from_str(title),
                Some(sel!(command:)),
                ns_string!(""),
            );
            item.setTarget(Some(self));
            item.setTag(tag);
            item.setState(if on {
                NSControlStateValueOn
            } else {
                NSControlStateValueOff
            });
            item
        }
    }
    fn fill(&self, menu: &NSMenu) {
        let mtm = self.mtm();
        menu.removeAllItems();
        let add = |tag, title: &str, on| menu.addItem(&self.item(tag, title, on));
        let line = || menu.addItem(&NSMenuItem::separatorItem(mtm));
        let sub = |title: &str, base: isize, choices: &[&str], selected: Option<usize>| {
            let child = NSMenu::new(mtm);
            for (i, label) in choices.iter().enumerate() {
                child.addItem(&self.item(base + i as isize, label, selected == Some(i)));
            }
            let parent = NSMenuItem::new(mtm);
            parent.setTitle(&NSString::from_str(title));
            parent.setSubmenu(Some(&child));
            menu.addItem(&parent);
        };
        let w = self.window();
        let shown = w.isVisible();
        add(REFRESH, "今すぐ更新", false);
        add(HISTORY, "使用率の推移を表示", false);
        add(
            TOGGLE,
            if shown {
                "ウィジェットを隠す"
            } else {
                "ウィジェットを表示"
            },
            false,
        );
        add(TOP, "常に最前面", w.level() == NSFloatingWindowLevel);
        add(AUTOSTART, "ログイン時に自動起動", platform::autostart());
        let theme = Appearance::from_json(&prefs());
        sub(
            "背景色",
            COLOR,
            &["ミッドナイト", "ネイビー", "フォレスト", "プラム"],
            COLORS.iter().position(|c| *c == theme.rgb),
        );
        sub(
            "背景の不透明度",
            ALPHA,
            &["100%", "92%", "80%", "60%", "35%", "0%（透明）"],
            OPACITY.iter().position(|v| *v == theme.opacity),
        );
        sub(
            "角丸",
            RADIUS,
            &["なし", "小", "中", "大"],
            RADII.iter().position(|v| *v == theme.radius),
        );
        let size = w.frame().size;
        sub(
            "サイズ",
            SIZE,
            &SIZES.map(|s| s.0),
            SIZES.iter().position(|s| s.1 == size),
        );
        add(SETTINGS, "設定ファイルを開く", false);
        let rows = self.ivars().rows.borrow();
        if pages(rows.len()) > 1 {
            line();
            add(PREVIOUS, "前のページ", false);
            add(NEXT, "次のページ", false);
        }
        line();
        for (i, row) in rows.iter().enumerate().take(100) {
            let i = i as isize;
            match row.provider.as_str() {
                "codex" => {
                    add(
                        LOGIN + i,
                        &format!("{} · デバイスコード認証", row.name),
                        false,
                    );
                    add(
                        LOGIN_BROWSER + i,
                        &format!("{} · ブラウザ認証（予備）", row.name),
                        false,
                    );
                }
                "claude" => add(LOGIN + i, &format!("{} の認証を開く", row.name), false),
                _ => {}
            }
        }
        line();
        add(ADD_CODEX, "Codexアカウントを追加", false);
        add(ADD_CLAUDE, "Claudeアカウントを追加", false);
        add(ADD_AGY, "Antigravity を追加", false);
        line();
        add(EXIT, "終了", false);
    }
    fn run(&self, tag: isize) {
        let s = self.ivars();
        let choice = |base: isize| (tag - base) as usize;
        let theme = |change: &dyn Fn(&mut Appearance)| {
            let mut p = prefs();
            let mut t = Appearance::from_json(&p);
            change(&mut t);
            t.write(&mut p);
            let _ = save("widget.json", &p);
            self.redraw();
        };
        let login = |index: usize, device: bool| {
            let row = s.rows.borrow().get(index).cloned();
            if let Some(row) = row {
                crate::login(&row.id, device && row.provider == "codex");
            }
        };
        match tag {
            REFRESH => {
                crate::refresh();
                self.reload();
            }
            SETTINGS => crate::settings(),
            HISTORY => self.chart(),
            TOGGLE => self.set_visible(!self.window().isVisible()),
            EXIT => NSApplication::sharedApplication(self.mtm()).terminate(None),
            PREVIOUS => {
                s.page.set(s.page.get().saturating_sub(1));
                self.redraw();
            }
            NEXT => {
                let last = pages(s.rows.borrow().len()) - 1;
                s.page.set((s.page.get() + 1).min(last));
                self.redraw();
            }
            TOP => {
                let w = self.window();
                w.setLevel(if w.level() == NSFloatingWindowLevel {
                    NSNormalWindowLevel
                } else {
                    NSFloatingWindowLevel
                });
                self.remember();
            }
            AUTOSTART => crate::toggle_autostart(),
            ADD_CODEX => crate::add("codex"),
            ADD_CLAUDE => crate::add("claude"),
            ADD_AGY => crate::add("agy"),
            LOGIN..LOGIN_BROWSER => login(choice(LOGIN), true),
            LOGIN_BROWSER..2200 => login(choice(LOGIN_BROWSER), false),
            COLOR..4014 => theme(&|t| t.rgb = COLORS[choice(COLOR)]),
            ALPHA..4026 => theme(&|t| t.opacity = OPACITY[choice(ALPHA)]),
            RADIUS..4034 => theme(&|t| t.radius = RADII[choice(RADIUS)]),
            SIZE..4044 => self.resize(SIZES[choice(SIZE)].1),
            _ => {}
        }
    }
}

fn saved_size(p: &Value) -> NSSize {
    let side = |key: &str, base: f64, min: f64| {
        p[key]
            .as_f64()
            .filter(|n| n.is_finite())
            .unwrap_or(base)
            .clamp(min, MAX)
    };
    NSSize::new(
        side("width", BASE.width, MIN.width),
        side("height", BASE.height, MIN.height),
    )
}

pub fn show(chart: bool) {
    let mtm = MainThreadMarker::new().expect("the widget runs on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let controller: Retained<Controller> = {
        let this = Controller::alloc(mtm).set_ivars(State::default());
        // SAFETY: NSObject's init has this signature.
        unsafe { msg_send![super(this), init] }
    };
    let p = prefs();
    let size = saved_size(&p);
    let frame = rect(
        p["x"].as_f64().unwrap_or(0.),
        p["y"].as_f64().unwrap_or(0.),
        size.width,
        size.height,
    );
    // SAFETY: the window is kept in a Retained, so it must not release itself on close.
    let window = unsafe {
        let w = NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            frame,
            NSWindowStyleMask::Borderless | NSWindowStyleMask::Resizable,
            NSBackingStoreType::Buffered,
            false,
        );
        w.setReleasedWhenClosed(false);
        w
    };
    window.setTitle(ns_string!("Usage Monitor"));
    window.setOpaque(false);
    window.setBackgroundColor(Some(&NSColor::clearColor()));
    window.setHasShadow(true);
    window.setMovableByWindowBackground(true);
    window.setCollectionBehavior(NSWindowCollectionBehavior::CanJoinAllSpaces);
    window.setMinSize(MIN);
    window.setMaxSize(NSSize::new(MAX, MAX));
    if p["topmost"] == true {
        window.setLevel(NSFloatingWindowLevel);
    }
    // First launch, or the display it was on is gone.
    if p["x"].is_null() || window.screen().is_none() {
        window.center();
    }
    let view: Retained<View> = {
        let this = View::alloc(mtm).set_ivars(OnceCell::new());
        // SAFETY: NSView's designated initializer takes a frame.
        unsafe { msg_send![super(this), initWithFrame: rect(0., 0., size.width, size.height)] }
    };
    let _ = view.ivars().set(controller.clone());
    window.setContentView(Some(&view));

    let menu = NSMenu::new(mtm);
    // AppKit opens this for both right click and Control-click.
    // SAFETY: the menu is a valid NSMenu, and the view retains it.
    unsafe { view.setMenu(Some(&menu)) };
    menu.setDelegate(Some(ProtocolObject::from_ref(&*controller)));
    let status = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
    if let Some(button) = status.button(mtm) {
        match NSImage::imageWithSystemSymbolName_accessibilityDescription(
            ns_string!("gauge"),
            Some(ns_string!("Usage Monitor")),
        ) {
            Some(image) => button.setImage(Some(&image)),
            None => button.setTitle(ns_string!("UM")),
        }
    }
    status.setMenu(Some(&menu));

    let s = controller.ivars();
    let _ = s.window.set(window.clone());
    let _ = s.status.set(status);
    window.setDelegate(Some(ProtocolObject::from_ref(&*controller)));
    app.setDelegate(Some(ProtocolObject::from_ref(&*controller)));
    controller.reload();
    if p["visible"] != false {
        window.orderFrontRegardless();
    }
    if chart {
        controller.chart();
    }
    // SAFETY: `tick:` takes the timer; the run loop keeps the timer and its target alive.
    let _timer = unsafe {
        NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(
            10.,
            &controller,
            sel!(tick:),
            None,
            true,
        )
    };
    app.run();
}
