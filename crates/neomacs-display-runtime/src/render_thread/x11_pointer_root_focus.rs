//! X11 keyboard focus when the X server's input focus follows the pointer.
//!
//! EXWM focuses the root window when it exits (`exwm-input--exit`:
//! `SetInputFocus(root, revert-to PointerRoot)`), and an X session without a
//! window manager starts with focus at the root window / `PointerRoot`.
//! With input focus on the root window (or `PointerRoot`/`None`) the server
//! delivers key events to the window under the pointer, without sending any
//! FocusIn to that window.
//!
//! GNU Emacs takes every KeyPress the server delivered to one of its
//! windows (`xterm.c`: `any = x_any_window_to_frame (dpyinfo,
//! event->xany.window)`), so typing answers a prompt after EXWM has set the
//! focus to the root window.  winit's X11 backend instead routes key events
//! only while an XInput2 FocusIn has set its `active_window`; after a
//! FocusOut nothing sets it back, and `xinput_key_input` drops every
//! KeyPress the server still sends to our window — a shutdown prompt
//! (`save-buffers-kill-emacs` "Active processes exist; ...", or any other
//! prompt EXWM's exit exposes) can never be answered and the session looks
//! frozen while clients keep receiving keys.
//!
//! This module mirrors the server's pointer-follows-focus rule for
//! Neomacs' windows while the X input focus is the root window,
//! `PointerRoot`, or `None`:
//!
//! * when a window loses focus to that pointer-follows state and the
//!   pointer is over it, it takes X input focus again (an XInput2 FocusIn
//!   reaches winit, whose key routing is live again);
//! * while the pointer stays over it, the window keeps that focus;
//! * when the pointer leaves it, the focus returns to the root window so
//!   other clients again receive the keyboard while the pointer is over
//!   them;
//! * when the pointer enters a Neomacs window while the focus is in the
//!   pointer-follows state, that window takes the focus.
//!
//! A focus that X hands to a specific window (a window manager, another
//! client) leaves this mode alone.

/// Where the X server's input focus is, as `GetInputFocus` reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum X11FocusTarget {
    /// `PointerRoot`: the focus window is the root window of the pointer's
    /// screen and keys go to the window under the pointer.
    PointerRoot,
    /// `None`: the server discards keyboard events.
    None,
    /// A specific window (the root window included).
    Window(u32),
}

impl X11FocusTarget {
    /// Decode a `GetInputFocus` focus value.  The constants `None` (0) and
    /// `PointerRoot` (1) are not window ids; the root window is the
    /// regular window id `root`.
    pub(crate) fn from_focus_value(focus: u32) -> Self {
        match focus {
            0 => Self::None,
            1 => Self::PointerRoot,
            window => Self::Window(window),
        }
    }

    /// Whether the server routes keyboard events by pointer position
    /// instead of to a focused window: the focus is the root window,
    /// `PointerRoot`, or nobody.
    pub(crate) fn follows_pointer(self, root: u32) -> bool {
        matches!(self, Self::PointerRoot | Self::None) || self == Self::Window(root)
    }
}

/// What the render thread does after one X11 focus/pointer transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PointerRootAction {
    /// Nothing to do.
    None,
    /// The pointer is over this window and the focus is not held by a
    /// window: give it X input focus (`XSetInputFocus`).
    FocusWindow,
    /// The pointer left the window whose focus this policy took: hand the
    /// focus back to the root window.
    ReleaseToRoot,
}

/// Pointer-follows-focus emulation policy.
///
/// Pure state machine; the X11 calls live in [`X11PointerRootFocus`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PointerRootPolicy {
    /// The X window whose input focus this policy took because the server
    /// focused the root window / `PointerRoot` while the pointer was over
    /// it.  Only that window returns the focus to the root window when the
    /// pointer leaves.
    held: Option<u32>,
}

impl PointerRootPolicy {
    /// A Neomacs window `window` lost X input focus and the server now
    /// reports `target`.  `pointer_over` is whether the pointer is over
    /// `window`.
    pub(crate) fn focus_lost(
        &mut self,
        window: u32,
        target: X11FocusTarget,
        root: u32,
        pointer_over: bool,
    ) -> PointerRootAction {
        if self.held == Some(window) && target == X11FocusTarget::Window(window) {
            // The focus this policy asked for has already taken effect: a
            // FocusOut delivered for the same focus change sees our window
            // focused again.  Keep holding it.
            return PointerRootAction::None;
        }
        self.held = None;
        if target.follows_pointer(root) && pointer_over {
            self.held = Some(window);
            PointerRootAction::FocusWindow
        } else {
            PointerRootAction::None
        }
    }

    /// The pointer entered a Neomacs window `window` that currently has
    /// winit's focus (`focused`) while the server reports `target`.
    pub(crate) fn pointer_entered(
        &mut self,
        window: u32,
        target: X11FocusTarget,
        root: u32,
        focused: bool,
    ) -> PointerRootAction {
        if !focused && target.follows_pointer(root) {
            self.held = Some(window);
            PointerRootAction::FocusWindow
        } else {
            PointerRootAction::None
        }
    }

    /// The pointer left a Neomacs window `window` that currently has
    /// winit's focus (`focused`).
    pub(crate) fn pointer_left(&mut self, window: u32, focused: bool) -> PointerRootAction {
        if self.held == Some(window) && focused {
            self.held = None;
            PointerRootAction::ReleaseToRoot
        } else {
            PointerRootAction::None
        }
    }

    /// A window was destroyed: it cannot hold the focus this policy
    /// handed out any more.
    pub(crate) fn window_gone(&mut self) {
        self.held = None;
    }

    /// Whether the policy currently holds X input focus for `window`.
    #[cfg(test)]
    pub(crate) fn holds_focus(&self, window: u32) -> bool {
        self.held == Some(window)
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::{PointerRootAction, PointerRootPolicy, X11FocusTarget};
    use winit::window::{Window, WindowId};
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt as _, InputFocus, Window as XWindow};
    use x11rb::rust_connection::RustConnection;

    /// A private X connection for input-focus queries and for moving the
    /// focus.  It selects no events, so it takes nothing from winit's or
    /// EXWM's event masks.
    struct X11FocusConnection {
        conn: RustConnection,
        root: XWindow,
    }

    impl X11FocusConnection {
        fn connect() -> Option<Self> {
            let (conn, screen_num) = RustConnection::connect(None).ok()?;
            let root = conn.setup().roots.get(screen_num)?.root;
            Some(Self { conn, root })
        }

        /// The server's current keyboard focus (`GetInputFocus`).
        fn input_focus(&self) -> Option<X11FocusTarget> {
            let reply = self.conn.get_input_focus().ok()?.reply().ok()?;
            Some(X11FocusTarget::from_focus_value(reply.focus))
        }

        /// The top-level window under the pointer, if any (`QueryPointer`).
        fn pointer_child(&self) -> Option<XWindow> {
            let reply = self.conn.query_pointer(self.root).ok()?.reply().ok()?;
            Some(reply.child)
        }

        /// Move the X input focus to `window`, reverting to its parent on
        /// release, like GNU's `x_focus_frame` (`xterm.c`: `XSetInputFocus
        /// (display, window, RevertToParent, time)`).
        ///
        /// winit's `Window::focus_window` only sends `_NET_ACTIVE_WINDOW` to
        /// a window manager; with the focus at the root window nobody
        /// answers that message.
        fn focus_window(&self, window: XWindow) {
            let _ = self
                .conn
                .set_input_focus(InputFocus::PARENT, window, x11rb::CURRENT_TIME);
            let _ = self.conn.flush();
        }

        /// Return the keyboard focus to the root window, the state EXWM
        /// leaves an X session in after it exits: keys again follow the
        /// pointer.
        fn release_to_root(&self) {
            let _ =
                self.conn
                    .set_input_focus(InputFocus::POINTER_ROOT, self.root, x11rb::CURRENT_TIME);
            let _ = self.conn.flush();
        }
    }

    enum ConnectionState {
        Uninitialized,
        Connected(Box<X11FocusConnection>),
        Unavailable,
    }

    /// The render thread's X11 pointer-root focus emulation.
    pub(crate) struct X11PointerRootFocus {
        connection: ConnectionState,
        policy: PointerRootPolicy,
    }

    impl Default for X11PointerRootFocus {
        fn default() -> Self {
            Self {
                connection: ConnectionState::Uninitialized,
                policy: PointerRootPolicy::default(),
            }
        }
    }

    /// The X11 window id of a realized winit window, or `None` on a
    /// non-X11 backend.
    fn x11_window_id(window: &dyn Window) -> Option<XWindow> {
        let (id, _) = crate::native_window_id::x11_window_ids(window)?;
        u32::try_from(id).ok()
    }

    impl X11PointerRootFocus {
        fn ensure_connection(&mut self) {
            if matches!(self.connection, ConnectionState::Uninitialized) {
                self.connection = match X11FocusConnection::connect() {
                    Some(connection) => ConnectionState::Connected(Box::new(connection)),
                    None => ConnectionState::Unavailable,
                };
            }
        }

        fn connection(&self) -> Option<&X11FocusConnection> {
            match &self.connection {
                ConnectionState::Connected(connection) => Some(connection),
                _ => None,
            }
        }

        /// The X focus state the policy decides on, plus the top-level
        /// window under the pointer.
        fn focus_state(&mut self) -> Option<(X11FocusTarget, XWindow, XWindow)> {
            self.ensure_connection();
            let connection = self.connection()?;
            let target = connection.input_focus()?;
            let pointer_child = connection.pointer_child()?;
            Some((target, connection.root, pointer_child))
        }

        /// `WindowEvent::Focused(false)` for `window`.
        pub(crate) fn on_focus_lost(&mut self, window: &dyn Window) {
            let Some(window_id) = x11_window_id(window) else {
                return;
            };
            let Some((target, root, pointer_child)) = self.focus_state() else {
                return;
            };
            let action =
                self.policy
                    .focus_lost(window_id, target, root, pointer_child == window_id);
            tracing::debug!(
                "x11 pointer-root: focus lost window=0x{window_id:x} target={target:?} root=0x{root:x} pointer_child=0x{pointer_child:x} action={action:?}"
            );
            if action == PointerRootAction::FocusWindow
                && let Some(connection) = self.connection()
            {
                connection.focus_window(window_id);
            }
        }

        /// `WindowEvent::PointerEntered` for `window`.
        pub(crate) fn on_pointer_entered(&mut self, window: &dyn Window) {
            let Some(window_id) = x11_window_id(window) else {
                return;
            };
            let focused = window.has_focus();
            if focused {
                return;
            }
            let Some((target, root, _)) = self.focus_state() else {
                return;
            };
            if self
                .policy
                .pointer_entered(window_id, target, root, focused)
                == PointerRootAction::FocusWindow
                && let Some(connection) = self.connection()
            {
                connection.focus_window(window_id);
            }
        }

        /// `WindowEvent::PointerLeft` for `window`.
        pub(crate) fn on_pointer_left(&mut self, window: &dyn Window) {
            let Some(window_id) = x11_window_id(window) else {
                return;
            };
            let focused = window.has_focus();
            if self.policy.pointer_left(window_id, focused) == PointerRootAction::ReleaseToRoot
                && let Some(connection) = self.connection()
            {
                connection.release_to_root();
            }
        }

        /// `WindowEvent::Destroyed` for `window`: a destroyed window cannot
        /// hold the focus this policy handed it.
        pub(crate) fn on_window_destroyed(&mut self, _window_id: WindowId) {
            self.policy.window_gone();
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod imp {
    use winit::window::{Window, WindowId};

    /// Non-X11 builds never enter pointer-root focus emulation.
    #[derive(Default)]
    pub(crate) struct X11PointerRootFocus;

    impl X11PointerRootFocus {
        pub(crate) fn on_focus_lost(&mut self, _window: &dyn Window) {}
        pub(crate) fn on_pointer_entered(&mut self, _window: &dyn Window) {}
        pub(crate) fn on_pointer_left(&mut self, _window: &dyn Window) {}
        pub(crate) fn on_window_destroyed(&mut self, _window_id: WindowId) {}
    }
}

pub(crate) use imp::X11PointerRootFocus;

#[cfg(test)]
#[path = "x11_pointer_root_focus/tests/x11_pointer_root_focus_test.rs"]
mod tests;
