//! What a listener runs inside.
//!
//! A handler is arbitrary application code, and the first thing an application does in one is
//! create something reactive: a signal for the row it has just added, a stored value, a context.
//! Every one of those belongs to whichever scope was current when it was created, and with none
//! current they are discarded and leaked with nothing said — no panic, no log, and no observable
//! difference until a long-lived window has run out of memory.
//!
//! A listener runs inside the frame that dispatched it, and a frame runs inside its window's own
//! scope, so what a handler creates is owned by the window and freed when the window closes. That
//! is a property of two things being nested and nothing announces it, which is why it is asserted
//! here rather than assumed: nothing else in the suite would notice it stopping being true.

mod support;

use std::cell::Cell;
use std::rc::Rc;

use zgui_geom::{CssPx, Point};
use zgui_platform::SurfaceEvent;
use zgui_view::{BuildCx, IntoView, View};
use zgui_vocab::{Modifiers, PointerAction, PointerEvent, Timestamp};

/// The sheet the fixture is styled by: one element covering the whole window.
const CSS: &str = "root { display: block; width: 400px; height: 300px }
                   column { display: block; width: 400px; height: 300px }";

/// A press and a release over the middle of the window, which is a click on the only element in it.
fn click_at(action: PointerAction) -> SurfaceEvent {
    SurfaceEvent::Pointer {
        action,
        event: PointerEvent::mouse(Point::new(CssPx(200.0), CssPx(150.0))),
        modifiers: Modifiers::NONE,
        timestamp: Timestamp::ORIGIN,
    }
}

#[test]
fn what_a_listener_creates_belongs_to_the_window_and_is_disposed_of_with_it() {
    // Set from a cleanup registered *inside the handler*. With no owner current when the handler
    // runs, the registration is dropped on the floor and this stays false for ever.
    let cleaned = Rc::new(Cell::new(false));
    let clicks = Rc::new(Cell::new(0_u32));

    let recorded = Rc::clone(&cleaned);
    let counted = Rc::clone(&clicks);
    let mut app = support::app(CSS, move |cx: &mut BuildCx<'_>| {
        let recorded = Rc::clone(&recorded);
        let counted = Rc::clone(&counted);
        Box::new(
            zgui_elements::column()
                .class("root")
                .on(zgui_view::events::CLICK, move |_| {
                    counted.set(counted.get() + 1);
                    let recorded = Rc::clone(&recorded);
                    zgui_reactive::on_cleanup_local(move || recorded.set(true));
                })
                .into_view()
                .build(cx),
        )
    });

    app.settle(4);
    app.deliver_to_first(click_at(PointerAction::Moved));
    app.deliver_to_first(click_at(PointerAction::Pressed));
    app.deliver_to_first(click_at(PointerAction::Released));
    app.settle(4);
    assert_eq!(clicks.get(), 1, "the click reached the listener at all");
    assert!(
        !cleaned.get(),
        "the window is still open, so nothing it owns has been disposed of yet"
    );

    app.shut_down();
    drop(app);
    assert!(
        cleaned.get(),
        "what the handler created was owned by nothing, so closing the window freed nothing"
    );
}

thread_local! {
    /// Whether the poll context below is entered on this thread.
    static ENTERED: Cell<bool> = const { Cell::new(false) };
}

/// A poll context that records whether it is entered.
struct Recording;

impl zgui_reactive::PollContext for Recording {
    fn enter(&self, poll: &mut dyn FnMut()) {
        let outer = ENTERED.replace(true);
        poll();
        ENTERED.set(outer);
    }
}

/// A listener runs inside the poll context, so it reaches the runtime a UI-thread task reaches.
#[test]
fn a_listener_runs_inside_the_installed_poll_context() {
    let entered = Rc::new(Cell::new(None));
    let recorded = Rc::clone(&entered);
    let mut app = support::app(CSS, move |cx: &mut BuildCx<'_>| {
        let recorded = Rc::clone(&recorded);
        Box::new(
            zgui_elements::column()
                .class("root")
                .on(zgui_view::events::CLICK, move |_| {
                    recorded.set(Some(ENTERED.get()));
                })
                .into_view()
                .build(cx),
        )
    });
    zgui_reactive::set_poll_context(Rc::new(Recording));

    app.settle(4);
    app.deliver_to_first(click_at(PointerAction::Moved));
    app.deliver_to_first(click_at(PointerAction::Pressed));
    app.deliver_to_first(click_at(PointerAction::Released));
    app.settle(4);
    assert_eq!(
        entered.get(),
        Some(true),
        "the listener ran outside the context"
    );
    app.shut_down();
}

#[test]
fn activating_a_pointer_focused_control_with_space_or_enter_shows_the_focus_ring() {
    use zgui_vocab::{KeyCode, KeyEvent, KeyState, NamedKey, PhysicalKey, UiState};

    let clicks = Rc::new(Cell::new(0_u32));
    let counted = Rc::clone(&clicks);
    let node_ref = zgui_view::NodeRef::new();
    let mut app = support::app(
        "control { display: block; width: 400px; height: 300px }",
        move |cx: &mut BuildCx<'_>| {
            let counted = Rc::clone(&counted);
            Box::new(
                zgui_elements::control()
                    .node_ref(node_ref)
                    .class("root")
                    .tabindex(zgui_elements::Focus::Sequential)
                    .on(zgui_view::events::CLICK, move |_| {
                        counted.set(counted.get() + 1);
                    })
                    .into_view()
                    .build(cx),
            )
        },
    );

    app.settle(4);
    app.deliver_to_first(click_at(PointerAction::Moved));
    app.deliver_to_first(click_at(PointerAction::Pressed));
    app.deliver_to_first(click_at(PointerAction::Released));
    app.settle(4);
    assert_eq!(clicks.get(), 1);

    let control_state = |app: &zgui_platform_headless::Harness<zgui_runtime::Runtime>| {
        let id = node_ref.get().expect("the control is mounted");
        let key = zgui_view_dom::id::to_document(id).expect("the node belongs to a document");
        let window = &app.app().windows()[0];
        let doc = window.document().borrow();
        let index = doc.store().index_of(key).expect("the node is live");
        doc.store().core(index).ui_state()
    };
    assert!(control_state(&app).contains(UiState::FOCUS));
    assert!(
        !control_state(&app).contains(UiState::FOCUS_RING),
        "pointer click focuses without showing the focus ring"
    );

    let space = SurfaceEvent::Key {
        state: KeyState::Pressed,
        event: KeyEvent::named(NamedKey::Space, PhysicalKey::Code(KeyCode::Space)),
        modifiers: Modifiers::NONE,
        timestamp: Timestamp::ORIGIN,
    };
    app.deliver_to_first(space);
    app.settle(4);

    assert_eq!(clicks.get(), 2);
    assert!(
        control_state(&app).contains(UiState::FOCUS_RING),
        "activating with Space should make the focus ring visible"
    );
}
