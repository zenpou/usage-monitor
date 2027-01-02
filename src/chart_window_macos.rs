//! Window showing how the percentages changed.
use crate::{
    appearance::Appearance,
    chart::{self, MIN, SIZE, Shape},
    engine::{now, read, save},
    history::{self, History},
    view::Row,
    widget::{draw_text, rect, rgb},
};
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained, runtime::NSObjectProtocol,
};
use objc2_app_kit::{
    NSBackingStoreType, NSBezierPath, NSEvent, NSTrackingArea, NSTrackingAreaOptions, NSView,
    NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{NSRect, NSSize, ns_string};
use std::{
    cell::{Cell, RefCell},
    time::SystemTime,
};

#[derive(Default)]
pub struct State {
    rows: RefCell<Vec<Row>>,
    history: RefCell<History>,
    read: Cell<Option<SystemTime>>,
    days: Cell<i64>,
    cursor: Cell<Option<(f64, f64)>>,
}

define_class!(
    // SAFETY: NSView has no subclassing requirements beyond main-thread use; no Drop.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "UsageMonitorChart"]
    #[ivars = State]
    struct ChartView;

    unsafe impl NSObjectProtocol for ChartView {}

    impl ChartView {
        #[unsafe(method(isFlipped))]
        fn flipped(&self) -> bool {
            true
        }
        #[unsafe(method(acceptsFirstMouse:))]
        fn first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            self.draw();
        }
        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            self.ivars().cursor.set(Some(self.position(event)));
            self.setNeedsDisplay(true);
        }
        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            self.ivars().cursor.set(None);
            self.setNeedsDisplay(true);
        }
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let Some(days) = chart::clicked(self.position(event)) else {
                return;
            };
            self.ivars().days.set(days);
            let mut prefs = read("widget.json");
            if !prefs.is_object() {
                prefs = serde_json::json!({});
            }
            prefs["history_days"] = days.into();
            let _ = save("widget.json", &prefs);
            self.setNeedsDisplay(true);
        }
    }
);

impl ChartView {
    fn position(&self, event: &NSEvent) -> (f64, f64) {
        let p = self.convertPoint_fromView(event.locationInWindow(), None);
        (p.x, p.y)
    }
    fn reload(&self) {
        let s = self.ivars();
        *s.rows.borrow_mut() = crate::view::rows(&crate::snapshot());
        let changed = history::changed();
        if s.read.get().is_none() || s.read.get() != changed {
            *s.history.borrow_mut() = history::load();
            s.read.set(changed);
        }
        self.setNeedsDisplay(true);
    }
    fn draw(&self) {
        let s = self.ivars();
        let size = self.bounds().size;
        let shapes = chart::scene(&chart::View {
            size: (size.width, size.height),
            background: Appearance::from_json(&read("widget.json")).rgb,
            rows: &s.rows.borrow(),
            history: &s.history.borrow(),
            days: s.days.get(),
            now: now(),
            gap: history::gap(crate::interval()),
            cursor: s.cursor.get(),
        });
        for shape in shapes {
            match shape {
                Shape::Rect {
                    area: [x, y, w, h],
                    color,
                } => {
                    rgb(color, 1.).setFill();
                    NSBezierPath::fillRect(rect(x, y, w, h));
                }
                Shape::Text {
                    area: [x, y, w, h],
                    text,
                    size,
                    color,
                    bold,
                    right,
                } => {
                    let line = size * 1.4;
                    let area = rect(x, y + (h - line) / 2., w, line);
                    draw_text(&text, area, size, color, bold, right);
                }
            }
        }
    }
}

pub struct Chart {
    window: Retained<NSWindow>,
    view: Retained<ChartView>,
}
impl Chart {
    pub fn new(mtm: MainThreadMarker) -> Self {
        let frame = rect(0., 0., SIZE.0, SIZE.1);
        // SAFETY: the window is kept in a Retained, so it must not release itself on close.
        let window = unsafe {
            let w = NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                frame,
                NSWindowStyleMask::Titled
                    | NSWindowStyleMask::Closable
                    | NSWindowStyleMask::Miniaturizable
                    | NSWindowStyleMask::Resizable,
                NSBackingStoreType::Buffered,
                false,
            );
            w.setReleasedWhenClosed(false);
            w
        };
        window.setTitle(ns_string!("使用率の推移"));
        window.setContentMinSize(NSSize::new(MIN.0, MIN.1));
        let view: Retained<ChartView> = {
            let this = ChartView::alloc(mtm).set_ivars(State::default());
            // SAFETY: NSView's designated initializer takes a frame.
            unsafe { msg_send![super(this), initWithFrame: frame] }
        };
        view.ivars()
            .days
            .set(chart::period(&read("widget.json")["history_days"]));
        // SAFETY: the view handles the mouse events the area sends, and owns the area.
        unsafe {
            let area = NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                frame,
                NSTrackingAreaOptions::MouseMoved
                    | NSTrackingAreaOptions::MouseEnteredAndExited
                    | NSTrackingAreaOptions::ActiveAlways
                    | NSTrackingAreaOptions::InVisibleRect,
                Some(&view),
                None,
            );
            view.addTrackingArea(&area);
        }
        window.setContentView(Some(&view));
        window.center();
        Self { window, view }
    }
    pub fn show(&self) {
        self.view.reload();
        if self.window.isMiniaturized() {
            self.window.deminiaturize(None);
        }
        self.window.makeKeyAndOrderFront(None);
        self.window.orderFrontRegardless();
    }
    pub fn tick(&self) {
        if self.window.isVisible() {
            self.view.reload();
        }
    }
}
