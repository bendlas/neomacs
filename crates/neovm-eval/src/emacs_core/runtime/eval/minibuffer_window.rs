//! The minibuffer's window: GNU's `minibuf_window` and the active-minibuffer
//! window queries (`src/minibuf.c`, `src/window.c:103`).
//!
//! GNU keeps `minibuf_window` as one C global that `choose_minibuf_frame`,
//! `move_minibuffers_onto_frame` and `set-minibuffer-window` repoint; Neomacs
//! derives the same window from the active minibuffer session and the
//! selected frame.  These are `Context` methods on the minibuffer-window
//! domain, kept out of the `eval` facade like the other domain children
//! (`use super::*` keeps the parent's view of `Context` and its imports).

use super::*;
use crate::emacs_core::eval::data::minibuffer_entry::MinibufferManagerExt;

impl Context {
    #[cfg_attr(feature = "test-support", visibility::make(pub))]
    pub(crate) fn minibuffer_is_active(&self) -> bool {
        self.minibuffers.is_active()
    }

    pub fn active_minibuffer_window_id(&self) -> Option<WindowId> {
        if let Some(wid) = *self.active_minibuffer_window {
            return Some(wid);
        }
        let state = self.minibuffers.current()?;

        for frame_id in self.frames.frame_list() {
            let Some(frame) = self.frames.get(frame_id) else {
                continue;
            };
            if let Some(minibuffer_wid) = frame.minibuffer_window
                && let Some(window) = frame.find_window(minibuffer_wid)
                && window.buffer_id() == Some(state.buffer_id)
            {
                return Some(minibuffer_wid);
            }
        }
        None
    }

    pub fn minibuffer_window_is_active(&self, window_id: WindowId) -> bool {
        self.active_minibuffer_window_id() == Some(window_id)
    }

    /// GNU's `minibuf_window` (`src/window.c:103`): the window that displays
    /// minibuffer contents.
    ///
    /// GNU keeps this as one global slot. `choose_minibuf_frame` points it at
    /// the selected frame's minibuffer window when a minibuffer starts or
    /// exits (`src/minibuf.c:115-131`), `move_minibuffers_onto_frame` follows
    /// frame switches, and `set-minibuffer-window` can point it at any live
    /// minibuffer window (`src/minibuf.c:240-252`). Neomacs has no such slot:
    /// while a minibuffer session is active its display window is the active
    /// minibuffer window, and otherwise the target is the selected frame's
    /// minibuffer window.
    ///
    /// Known gaps, both pre-existing: an explicit `set-minibuffer-window`
    /// target is not remembered (that builtin notes the missing slot), and a
    /// selected frame without a minibuffer window (a child or tooltip frame)
    /// does not inherit the previous target the way GNU's global does.
    #[doc(hidden)]
    pub fn minibuf_window_id(&self) -> Option<WindowId> {
        self.active_minibuffer_window_id().or_else(|| {
            self.frames
                .selected_frame()
                .and_then(|frame| frame.minibuffer_window)
        })
    }

    /// Window that invoked the currently active minibuffer.
    ///
    /// GNU keeps this window's mode/header line active while the minibuffer
    /// owns input selection (`minibuffer-selected-window`).
    pub fn minibuffer_selected_window_id(&self) -> Option<WindowId> {
        // GNU window.c returns the saved caller only while a minibuffer is
        // selected, at positive minibuffer depth, and the caller is live.
        // Keep the saved identity for nested reads/window-configuration
        // restoration; deletion invalidates the query, not the session.
        if !self.minibuffer_is_active() {
            return None;
        }
        let selected_frame = self.frames.selected_frame()?;
        if selected_frame.minibuffer_window != Some(selected_frame.selected_window) {
            return None;
        }
        let caller = (*self.minibuffer_selected_window)?;
        super::display_query_hooks::window_domain_frame_of(
            crate::emacs_core::eval::data::window_state::WindowDomain::Live,
            &self.frames,
            caller,
        )?;
        Some(caller)
    }

    #[cfg(any(test, feature = "test-support"))]
    #[cfg_attr(feature = "test-support", visibility::make(pub))]
    pub(crate) fn activate_minibuffer_window_for_buffer(
        &mut self,
        minibuf_id: BufferId,
        prompt: neovm_value::heap_types::LispString,
        initial_input: Option<neovm_value::heap_types::LispString>,
    ) -> Result<Option<WindowId>, Flow> {
        let entry_level = {
            let state = self.minibuffers.read_from_minibuffer_lisp(
                minibuf_id,
                &prompt,
                initial_input.as_ref(),
                None,
            )?;
            let depth = std::num::NonZeroUsize::new(state.depth)
                .expect("an active minibuffer has nonzero depth");
            neovm_value::minibuffer_state::MinibufferEntryLevel::from_depth(depth)
        };

        let frame_id = {
            let mut buffers = neovm_edit::buffer::BufferManagerMut::new(&mut self.edit.buffers);
            super::display_query_hooks::ensure_selected_frame_id(&mut self.frames, &mut buffers)
        };
        let Some(frame) = self.frames.get(frame_id) else {
            let _ = self.select_current_buffer(minibuf_id, super::BufferRecording::Recorded);
            return Ok(None);
        };
        let Some(minibuffer_window_id) = frame.minibuffer_window else {
            let _ = self.select_current_buffer(minibuf_id, super::BufferRecording::Recorded);
            return Ok(None);
        };
        let previous_selected_window = frame.selected_window;
        if frame.find_window(minibuffer_window_id).is_some() {
            // GNU minibuf.c:828 publishes set_window_buffer before normal
            // Fselect_window; no Lisp executes until this transition commits.
            self.gnu_mark_window_mode_line(minibuffer_window_id);
            if previous_selected_window != minibuffer_window_id {
                self.gnu_mark_selection(Some(previous_selected_window), minibuffer_window_id, true);
            }
        }

        {
            let mut buffers = neovm_edit::buffer::BufferManagerMut::new(&mut self.edit.buffers);
            super::display_query_hooks::remember_selected_window_point(
                &mut self.frames,
                &mut buffers,
                frame_id,
            );
        }
        if let Some(frame) = self.frames.get_mut(frame_id) {
            if let Some(window) = frame.find_window_mut(minibuffer_window_id) {
                window.set_buffer(minibuf_id);
                if let crate::emacs_core::eval::data::window_state::Window::Leaf {
                    hscroll, ..
                } = window
                {
                    *hscroll = 0;
                }
                window.set_suspend_auto_hscroll(false);
                let mut buffers = neovm_edit::buffer::BufferManagerMut::new(&mut self.edit.buffers);
                crate::emacs_core::eval::data::window_markers::attach_window_position_markers(
                    &mut buffers,
                    window,
                );
            }
            let _ = frame.select_window(minibuffer_window_id);
        }
        let _ = self.select_current_buffer(minibuf_id, super::BufferRecording::Recorded);
        crate::emacs_core::eval::data::minibuffer::MinibufferSelectedWindowUpdate::for_entry(
            entry_level,
            previous_selected_window,
            minibuffer_window_id,
        )
        .apply(&mut self.minibuffer_selected_window);
        *self.active_minibuffer_window = Some(minibuffer_window_id);
        Ok(Some(minibuffer_window_id))
    }

    /// GNU `do_switch_frame` (`src/frame.c:2026`) -> `move_minibuffers_onto_frame`
    /// (`src/minibuf.c:195`): when the selected frame changes while a minibuffer
    /// is active (`minibuf_level > 0`), and `minibuffer-follows-selected-frame`
    /// is t (the default) or the old frame is about to be deleted, move the
    /// active minibuffer stack onto the new frame's minibuffer window
    /// (`zip_minibuffer_stacks`, `src/minibuf.c:146`).
    ///
    /// The innermost active minibuffer buffer becomes the buffer of the new
    /// frame's minibuffer window (with the source window's start and point),
    /// the old frame's minibuffer window returns to the inactive minibuffer
    /// (` *Minibuf-0*`), and the active session's unwind state follows so
    /// teardown restores the frame that now displays the minibuffer. Returns
    /// true when a minibuffer was moved.
    ///
    /// The caller mirrors GNU's `sf->select_mini_window_flag`: when the old
    /// frame had its minibuffer window selected, the new frame's minibuffer
    /// window (not the requested window) is selected (src/frame.c:2024-2052).
    pub fn move_minibuffers_onto_frame(
        &mut self,
        from_frame: FrameId,
        to_frame: FrameId,
        for_deletion: bool,
    ) -> bool {
        if self.minibuffers.depth() == 0 || from_frame == to_frame {
            return false;
        }
        // GNU `minibuf_follows_frame`: the *default* top-level value must be t
        // (a dynamic let-binding does not disable the move).
        let follows = {
            let sym = intern("minibuffer-follows-selected-frame");
            crate::emacs_core::data::default_value_in_state(
                self.obarray(),
                Some(&self.edit.buffers.buffer_defaults),
                sym,
            )
            .is_some_and(|value| value.is_t())
        };
        if !(for_deletion || follows) {
            return false;
        }
        let (
            from_mini,
            to_mini,
            to_prev_selected_window,
            to_prev_buffer,
            to_prev_start,
            to_prev_point,
            from_start,
        ) = {
            let Some(from) = self.frames.get(from_frame) else {
                return false;
            };
            let Some(to) = self.frames.get(to_frame) else {
                return false;
            };
            let (Some(from_mini), Some(to_mini)) = (from.minibuffer_window, to.minibuffer_window)
            else {
                return false;
            };
            if from_mini == to_mini {
                return false;
            }
            // GNU requires both minibuffer windows to be live.
            if from.find_window(from_mini).is_none() || to.find_window(to_mini).is_none() {
                return false;
            }
            let (to_prev_buffer, to_prev_start, to_prev_point) = match to.find_window(to_mini) {
                Some(crate::emacs_core::eval::data::window_state::Window::Leaf {
                    buffer_id,
                    window_start,
                    point,
                    ..
                }) => (Some(*buffer_id), *window_start, *point),
                _ => (None, LispCharPos1::ONE, LispCharPos1::ONE),
            };
            let from_start = match from.find_window(from_mini) {
                Some(crate::emacs_core::eval::data::window_state::Window::Leaf {
                    window_start,
                    ..
                }) => *window_start,
                _ => LispCharPos1::ONE,
            };
            (
                from_mini,
                to_mini,
                to.selected_window,
                to_prev_buffer,
                to_prev_start,
                to_prev_point,
                from_start,
            )
        };
        let Some(active_buffer) = self
            .minibuffers
            .state_stack
            .last()
            .map(|state| state.buffer_id)
        else {
            return false;
        };
        // GNU `zip_minibuffer_stacks` uses `Fwindow_point (source_window)`,
        // which reads the live buffer point of the selected source window.
        // In Neomacs the Window Leaf's point field can lag the buffer's point,
        // so read the active minibuffer buffer's point directly.
        let active_point = self
            .edit
            .buffers
            .get(active_buffer)
            .map(|buffer| buffer.point_lisp_char_pos())
            .unwrap_or(LispCharPos1::ONE);
        // The inactive minibuffer ` *Minibuf-0*` that the old frame's window
        // gets back (GNU `nth_minibuffer (0)` in `zip_minibuffer_stacks`).
        let inactive_buffer = self
            .edit
            .buffers
            .find_buffer_by_name(" *Minibuf-0*")
            .unwrap_or_else(|| self.edit.buffers.create_buffer(" *Minibuf-0*"));

        self.gnu_mark_window_mode_line(to_mini);
        self.gnu_mark_window_mode_line(from_mini);

        // Put the active minibuffer in the new frame's minibuffer window and
        // return the old frame's minibuffer window to the inactive minibuffer.
        if let Some(to) = self.frames.get_mut(to_frame)
            && let Some(window) = to.find_window_mut(to_mini)
        {
            window.set_buffer(active_buffer);
            window.set_suspend_auto_hscroll(false);
            let mut buffers = neovm_edit::buffer::BufferManagerMut::new(&mut self.edit.buffers);
            crate::emacs_core::eval::data::window_markers::attach_window_position_markers(
                &mut buffers,
                window,
            );
            // GNU `zip_minibuffer_stacks` copies the source window's start
            // and point onto the destination window so the prompt's typing
            // cursor (and the answer text) move with the minibuffer.
            crate::emacs_core::eval::data::window_markers::set_window_start_with_marker(
                &mut buffers,
                window,
                from_start,
            );
            crate::emacs_core::eval::data::window_markers::set_window_point_with_marker(
                &mut buffers,
                window,
                active_point,
            );
        }
        if let Some(from) = self.frames.get_mut(from_frame)
            && let Some(window) = from.find_window_mut(from_mini)
        {
            window.set_buffer(inactive_buffer);
            let mut buffers = neovm_edit::buffer::BufferManagerMut::new(&mut self.edit.buffers);
            crate::emacs_core::eval::data::window_markers::attach_window_position_markers(
                &mut buffers,
                window,
            );
        }
        *self.active_minibuffer_window = Some(to_mini);

        // The active session's unwind record must restore the frame that now
        // owns the minibuffer window.
        for binding in self.specpdl.iter_mut().rev() {
            if let SpecBinding::NativeUnwind {
                action: NativeUnwindAction::MinibufferSession { state },
            } = binding
                && let Some(saved) = state.active_window_state.as_mut()
                && saved.minibuffer_window_id == from_mini
            {
                saved.minibuffer_frame = crate::emacs_core::reader::MinibufferOwnerFrame(to_frame);
                saved.minibuffer_window_id = to_mini;
                saved.previous_minibuffer_frame_selected_window = to_prev_selected_window;
                saved.previous_minibuffer_buffer = to_prev_buffer;
                saved.previous_minibuffer_window_start = to_prev_start;
                saved.previous_minibuffer_point = to_prev_point;
                break;
            }
        }
        true
    }
}
