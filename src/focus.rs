//! Keyboard and pointer focus targets.

use std::{borrow::Cow, sync::Arc};

use smithay::{
    backend::input::KeyState,
    desktop::{LayerSurface, PopupKind, Window, WindowSurface},
    input::{
        Seat,
        dnd::{DndFocus, OfferData, Source},
        keyboard::{KeyboardTarget, KeysymHandle, ModifiersState},
        pointer::{
            AxisFrame, ButtonEvent, GestureHoldBeginEvent, GestureHoldEndEvent, GesturePinchBeginEvent,
            GesturePinchEndEvent, GesturePinchUpdateEvent, GestureSwipeBeginEvent, GestureSwipeEndEvent,
            GestureSwipeUpdateEvent, MotionEvent, PointerTarget, RelativeMotionEvent,
        },
        touch::{DownEvent, FrameMarker, OrientationEvent, ShapeEvent, TouchTarget, UpEvent},
    },
    reexports::wayland_server::{DisplayHandle, backend::ObjectId, protocol::wl_surface::WlSurface},
    utils::{IsAlive, Logical, Point, Serial},
    wayland::{seat::WaylandFocus, selection::data_device::WlOfferData},
    xwayland::{X11Surface, xwm::XwmOfferData},
};

use smithay::backend::input::InputTime;

use crate::state::Brackhorn;

#[derive(Debug, Clone, PartialEq)]
pub enum KeyboardFocusTarget {
    Window(Window),
    Layer(LayerSurface),
    Popup(PopupKind),
    Lock(WlSurface),
}

impl IsAlive for KeyboardFocusTarget {
    fn alive(&self) -> bool {
        match self {
            Self::Window(w) => w.alive(),
            Self::Layer(l) => l.alive(),
            Self::Popup(p) => p.alive(),
            Self::Lock(s) => s.alive(),
        }
    }
}

impl KeyboardFocusTarget {
    fn inner(&self) -> &dyn KeyboardTarget<Brackhorn> {
        match self {
            Self::Window(w) => match w.underlying_surface() {
                WindowSurface::Wayland(t) => t.wl_surface(),
                WindowSurface::X11(s) => s,
            },
            Self::Layer(l) => l.wl_surface(),
            Self::Popup(p) => p.wl_surface(),
            Self::Lock(s) => s,
        }
    }
}

impl KeyboardTarget<Brackhorn> for KeyboardFocusTarget {
    fn enter(&self, seat: &Seat<Brackhorn>, data: &mut Brackhorn, keys: Vec<KeysymHandle<'_>>, serial: Serial) {
        self.inner().enter(seat, data, keys, serial)
    }
    fn leave(&self, seat: &Seat<Brackhorn>, data: &mut Brackhorn, serial: Serial) {
        self.inner().leave(seat, data, serial)
    }
    fn key(
        &self,
        seat: &Seat<Brackhorn>,
        data: &mut Brackhorn,
        key: KeysymHandle<'_>,
        state: KeyState,
        serial: Serial,
        time: InputTime,
    ) {
        self.inner().key(seat, data, key, state, serial, time)
    }
    fn modifiers(&self, seat: &Seat<Brackhorn>, data: &mut Brackhorn, modifiers: ModifiersState, serial: Serial) {
        self.inner().modifiers(seat, data, modifiers, serial)
    }
}

impl WaylandFocus for KeyboardFocusTarget {
    fn wl_surface(&self) -> Option<Cow<'_, WlSurface>> {
        match self {
            Self::Window(w) => w.wl_surface(),
            Self::Layer(l) => Some(Cow::Borrowed(l.wl_surface())),
            Self::Popup(p) => Some(Cow::Borrowed(p.wl_surface())),
            Self::Lock(s) => Some(Cow::Borrowed(s)),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum PointerFocusTarget {
    WlSurface(WlSurface),
    X11Surface(X11Surface),
}

impl IsAlive for PointerFocusTarget {
    fn alive(&self) -> bool {
        match self {
            Self::WlSurface(s) => s.alive(),
            Self::X11Surface(s) => s.alive(),
        }
    }
}

impl PointerFocusTarget {
    fn inner(&self) -> &dyn PointerTarget<Brackhorn> {
        match self {
            Self::WlSurface(s) => s,
            Self::X11Surface(s) => s,
        }
    }

    fn inner_touch(&self) -> &dyn TouchTarget<Brackhorn> {
        match self {
            Self::WlSurface(s) => s,
            Self::X11Surface(s) => s,
        }
    }
}

impl From<WlSurface> for PointerFocusTarget {
    fn from(s: WlSurface) -> Self {
        Self::WlSurface(s)
    }
}

impl From<PopupKind> for KeyboardFocusTarget {
    fn from(p: PopupKind) -> Self {
        Self::Popup(p)
    }
}

impl From<KeyboardFocusTarget> for PointerFocusTarget {
    fn from(k: KeyboardFocusTarget) -> Self {
        match k {
            KeyboardFocusTarget::Window(w) => match w.underlying_surface() {
                WindowSurface::Wayland(t) => Self::WlSurface(t.wl_surface().clone()),
                WindowSurface::X11(s) => Self::X11Surface(s.clone()),
            },
            KeyboardFocusTarget::Layer(l) => Self::WlSurface(l.wl_surface().clone()),
            KeyboardFocusTarget::Popup(p) => Self::WlSurface(p.wl_surface().clone()),
            KeyboardFocusTarget::Lock(s) => Self::WlSurface(s),
        }
    }
}

impl From<X11Surface> for PointerFocusTarget {
    fn from(s: X11Surface) -> Self {
        Self::X11Surface(s)
    }
}

impl WaylandFocus for PointerFocusTarget {
    fn wl_surface(&self) -> Option<Cow<'_, WlSurface>> {
        match self {
            Self::WlSurface(s) => Some(Cow::Borrowed(s)),
            Self::X11Surface(s) => s.wl_surface().map(Cow::Owned),
        }
    }
    fn same_client_as(&self, object_id: &ObjectId) -> bool {
        match self {
            Self::WlSurface(s) => s.same_client_as(object_id),
            Self::X11Surface(s) => s.same_client_as(object_id),
        }
    }
}

impl PointerTarget<Brackhorn> for PointerFocusTarget {
    fn enter(&self, seat: &Seat<Brackhorn>, data: &mut Brackhorn, event: &MotionEvent) {
        self.inner().enter(seat, data, event)
    }
    fn motion(&self, seat: &Seat<Brackhorn>, data: &mut Brackhorn, event: &MotionEvent) {
        self.inner().motion(seat, data, event)
    }
    fn relative_motion(&self, seat: &Seat<Brackhorn>, data: &mut Brackhorn, event: &RelativeMotionEvent) {
        self.inner().relative_motion(seat, data, event)
    }
    fn button(&self, seat: &Seat<Brackhorn>, data: &mut Brackhorn, event: &ButtonEvent) {
        self.inner().button(seat, data, event)
    }
    fn axis(&self, seat: &Seat<Brackhorn>, data: &mut Brackhorn, frame: AxisFrame) {
        self.inner().axis(seat, data, frame)
    }
    fn frame(&self, seat: &Seat<Brackhorn>, data: &mut Brackhorn) {
        self.inner().frame(seat, data)
    }
    fn leave(&self, seat: &Seat<Brackhorn>, data: &mut Brackhorn, serial: Serial, time: InputTime) {
        self.inner().leave(seat, data, serial, time)
    }
    fn gesture_swipe_begin(&self, seat: &Seat<Brackhorn>, data: &mut Brackhorn, event: &GestureSwipeBeginEvent) {
        self.inner().gesture_swipe_begin(seat, data, event)
    }
    fn gesture_swipe_update(&self, seat: &Seat<Brackhorn>, data: &mut Brackhorn, event: &GestureSwipeUpdateEvent) {
        self.inner().gesture_swipe_update(seat, data, event)
    }
    fn gesture_swipe_end(&self, seat: &Seat<Brackhorn>, data: &mut Brackhorn, event: &GestureSwipeEndEvent) {
        self.inner().gesture_swipe_end(seat, data, event)
    }
    fn gesture_pinch_begin(&self, seat: &Seat<Brackhorn>, data: &mut Brackhorn, event: &GesturePinchBeginEvent) {
        self.inner().gesture_pinch_begin(seat, data, event)
    }
    fn gesture_pinch_update(&self, seat: &Seat<Brackhorn>, data: &mut Brackhorn, event: &GesturePinchUpdateEvent) {
        self.inner().gesture_pinch_update(seat, data, event)
    }
    fn gesture_pinch_end(&self, seat: &Seat<Brackhorn>, data: &mut Brackhorn, event: &GesturePinchEndEvent) {
        self.inner().gesture_pinch_end(seat, data, event)
    }
    fn gesture_hold_begin(&self, seat: &Seat<Brackhorn>, data: &mut Brackhorn, event: &GestureHoldBeginEvent) {
        self.inner().gesture_hold_begin(seat, data, event)
    }
    fn gesture_hold_end(&self, seat: &Seat<Brackhorn>, data: &mut Brackhorn, event: &GestureHoldEndEvent) {
        self.inner().gesture_hold_end(seat, data, event)
    }
}

impl TouchTarget<Brackhorn> for PointerFocusTarget {
    fn down(&self, seat: &Seat<Brackhorn>, data: &mut Brackhorn, event: &DownEvent) {
        self.inner_touch().down(seat, data, event)
    }
    fn up(&self, seat: &Seat<Brackhorn>, data: &mut Brackhorn, event: &UpEvent) {
        self.inner_touch().up(seat, data, event)
    }
    fn motion(&self, seat: &Seat<Brackhorn>, data: &mut Brackhorn, event: &smithay::input::touch::MotionEvent) {
        self.inner_touch().motion(seat, data, event)
    }
    fn frame(&self, seat: &Seat<Brackhorn>, data: &mut Brackhorn, marker: FrameMarker) {
        self.inner_touch().frame(seat, data, marker)
    }
    fn cancel(&self, seat: &Seat<Brackhorn>, data: &mut Brackhorn, marker: FrameMarker) {
        self.inner_touch().cancel(seat, data, marker)
    }
    fn shape(&self, seat: &Seat<Brackhorn>, data: &mut Brackhorn, event: &ShapeEvent) {
        self.inner_touch().shape(seat, data, event)
    }
    fn orientation(&self, seat: &Seat<Brackhorn>, data: &mut Brackhorn, event: &OrientationEvent) {
        self.inner_touch().orientation(seat, data, event)
    }
    fn last_frame(&self, seat: &Seat<Brackhorn>, data: &mut Brackhorn) -> Option<FrameMarker> {
        self.inner_touch().last_frame(seat, data)
    }
}

pub enum BrackhornOfferData<S: Source> {
    Wayland(WlOfferData<S>),
    X11(XwmOfferData<S>),
}

impl<S: Source> OfferData for BrackhornOfferData<S> {
    fn disable(&self) {
        match self {
            Self::Wayland(d) => d.disable(),
            Self::X11(d) => d.disable(),
        }
    }
    fn drop(&self) {
        match self {
            Self::Wayland(d) => d.drop(),
            Self::X11(d) => d.drop(),
        }
    }
    fn validated(&self) -> bool {
        match self {
            Self::Wayland(d) => d.validated(),
            Self::X11(d) => d.validated(),
        }
    }
}

impl DndFocus<Brackhorn> for PointerFocusTarget {
    type OfferData<S>
        = BrackhornOfferData<S>
    where
        S: Source;

    fn enter<S: Source>(
        &self,
        data: &mut Brackhorn,
        dh: &DisplayHandle,
        source: Arc<S>,
        seat: &Seat<Brackhorn>,
        location: Point<f64, Logical>,
        serial: &Serial,
    ) -> Option<BrackhornOfferData<S>> {
        match self {
            Self::WlSurface(s) => {
                DndFocus::enter(s, data, dh, source, seat, location, serial).map(BrackhornOfferData::Wayland)
            }
            Self::X11Surface(s) => {
                DndFocus::enter(s, data, dh, source, seat, location, serial).map(BrackhornOfferData::X11)
            }
        }
    }

    fn motion<S: Source>(
        &self,
        data: &mut Brackhorn,
        offer: Option<&mut BrackhornOfferData<S>>,
        seat: &Seat<Brackhorn>,
        location: Point<f64, Logical>,
        time: InputTime,
    ) {
        match (self, offer) {
            (Self::WlSurface(s), Some(BrackhornOfferData::Wayland(o))) => {
                DndFocus::motion(s, data, Some(o), seat, location, time)
            }
            (Self::WlSurface(s), None) => DndFocus::<Brackhorn>::motion::<S>(s, data, None, seat, location, time),
            (Self::X11Surface(s), Some(BrackhornOfferData::X11(o))) => {
                DndFocus::motion(s, data, Some(o), seat, location, time)
            }
            (Self::X11Surface(s), None) => DndFocus::<Brackhorn>::motion::<S>(s, data, None, seat, location, time),
            _ => {}
        }
    }

    fn leave<S: Source>(&self, data: &mut Brackhorn, offer: Option<&mut BrackhornOfferData<S>>, seat: &Seat<Brackhorn>) {
        match (self, offer) {
            (Self::WlSurface(s), Some(BrackhornOfferData::Wayland(o))) => DndFocus::leave(s, data, Some(o), seat),
            (Self::WlSurface(s), None) => DndFocus::<Brackhorn>::leave::<S>(s, data, None, seat),
            (Self::X11Surface(s), Some(BrackhornOfferData::X11(o))) => DndFocus::leave(s, data, Some(o), seat),
            (Self::X11Surface(s), None) => DndFocus::<Brackhorn>::leave::<S>(s, data, None, seat),
            _ => {}
        }
    }

    fn drop<S: Source>(&self, data: &mut Brackhorn, offer: Option<&mut BrackhornOfferData<S>>, seat: &Seat<Brackhorn>) {
        match (self, offer) {
            (Self::WlSurface(s), Some(BrackhornOfferData::Wayland(o))) => DndFocus::drop(s, data, Some(o), seat),
            (Self::WlSurface(s), None) => DndFocus::<Brackhorn>::drop::<S>(s, data, None, seat),
            (Self::X11Surface(s), Some(BrackhornOfferData::X11(o))) => DndFocus::drop(s, data, Some(o), seat),
            (Self::X11Surface(s), None) => DndFocus::<Brackhorn>::drop::<S>(s, data, None, seat),
            _ => {}
        }
    }
}
