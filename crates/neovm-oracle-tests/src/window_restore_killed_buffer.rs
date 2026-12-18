//! Oracle parity for `set-window-configuration` restoring a window whose
//! saved buffer was killed while the configuration was saved.
//!
//! GNU `Fset_window_configuration` (`src/window.c:7952-8000`) substitutes the
//! dead buffer with `other_buffer_safely` and then consults
//! `window-restore-killed-buffer-windows` (`src/window.c:9399`): with the
//! default nil policy a window that was dedicated to the dead buffer is tried
//! to be deleted at the end of the restore, its dedicated flag cleared; `t`
//! keeps it with the substitute buffer; `'dedicated` deletes only dedicated
//! windows; a function value keeps the window and is called at the end of
//! the restore with `(FRAME KEPT-WINDOWS 'configuration)`.  Every dead-buffer
//! window has its dedicated flag cleared (`wset_dedicated (w, Qnil)`,
//! `src/window.c:7998`) whichever branch was taken.  `FUNCTIONP` dispatches
//! first, so a symbol that is `fboundp` (like `delete`) takes the function
//! branch rather than the `'delete` one.
//!
//! A transient menu stores its buffer in a dedicated bottom side window and
//! kills that buffer while the minibuffer is read; when the minibuffer exits,
//! `read_minibuf`'s saved-window-configuration unwind restores the saved
//! configuration and this policy is what makes GNU delete the restored
//! window so that `transient--show` recreates the menu.  Missing the deletion
//! leaves the side window showing some unrelated buffer while the transient
//! keymap stays active.

use crate::common::return_if_neovm_enable_oracle_proptest_not_set;

use crate::common::assert_oracle_parity_expect;

/// Render every window the way the restore contract observes it.
const STATE: &str = r#"
(defun wkrb-state ()
  (mapcar (lambda (w)
            (list (buffer-name (window-buffer w))
                  (window-parameter w 'window-side)
                  (window-parameter w 'window-slot)
                  (window-dedicated-p w)))
          (window-list nil 'ignored)))
"#;

#[test]
fn oracle_restore_drops_dedicated_side_window_whose_buffer_was_killed() {
    return_if_neovm_enable_oracle_proptest_not_set!();

    let form = format!(
        r#"
{STATE}
(let* ((main (get-buffer-create "*wkrb-main*"))
       (side (get-buffer-create "*wkrb-side*"))
       (_ (switch-to-buffer main))
       (w (display-buffer-in-side-window
           side '((side . bottom) (dedicated . t) (inhibit-same-window . t))))
       (cfg (current-window-configuration)))
  (delete-window w)
  (kill-buffer side)
  (set-window-configuration cfg)
  (list window-restore-killed-buffer-windows
        (wkrb-state)))
"#
    );
    let expect = expect_test::expect![[r#""OK (nil ((\"*wkrb-main*\" nil nil nil)))""#]];
    assert_oracle_parity_expect(&form, expect);
}

#[test]
fn oracle_restore_keeps_killed_dedicated_side_window_under_policy_t() {
    return_if_neovm_enable_oracle_proptest_not_set!();

    let form = format!(
        r#"
{STATE}
(let* ((main (get-buffer-create "*wkrb-main*"))
       (side (get-buffer-create "*wkrb-side*"))
       (_ (switch-to-buffer main))
       (w (display-buffer-in-side-window
           side '((side . bottom) (dedicated . t) (inhibit-same-window . t))))
       (cfg (current-window-configuration)))
  (delete-window w)
  (kill-buffer side)
  (let ((window-restore-killed-buffer-windows t))
    (set-window-configuration cfg))
  (wkrb-state))
"#
    );
    let expect = expect_test::expect![[
        r#""OK ((\"*wkrb-main*\" nil nil nil) (\"*scratch*\" bottom 0 nil))""#
    ]];
    assert_oracle_parity_expect(&form, expect);
}

#[test]
fn oracle_restore_policy_dedicated_deletes_only_dedicated_window() {
    return_if_neovm_enable_oracle_proptest_not_set!();

    let form = format!(
        r#"
{STATE}
(let* ((main (get-buffer-create "*wkrb-main*"))
       (b (get-buffer-create "*wkrb-b*"))
       (_ (switch-to-buffer main))
       (w (split-window-below))
       (_ (set-window-buffer w b))
       (cfg (current-window-configuration)))
  (delete-window w)
  (kill-buffer b)
  (let ((window-restore-killed-buffer-windows 'dedicated))
    (set-window-configuration cfg))
  (list (length (wkrb-state))
        (mapcar (lambda (w) (list (car w) (nth 1 w) (nth 2 w)))
                (wkrb-state))))
"#
    );
    let expect =
        expect_test::expect![[r#""OK (2 ((\"*wkrb-main*\" nil nil) (\"*scratch*\" nil nil)))""#]];
    assert_oracle_parity_expect(&form, expect);

    // The dedicated side window is deleted; a plain split is kept.
    let form = format!(
        r#"
{STATE}
(let* ((main (get-buffer-create "*wkrb-main*"))
       (side (get-buffer-create "*wkrb-side*"))
       (_ (switch-to-buffer main))
       (w (display-buffer-in-side-window
           side '((side . bottom) (dedicated . t) (inhibit-same-window . t))))
       (cfg (current-window-configuration)))
  (delete-window w)
  (kill-buffer side)
  (let ((window-restore-killed-buffer-windows 'dedicated))
    (set-window-configuration cfg))
  (wkrb-state))
"#
    );
    let expect = expect_test::expect![[r#""OK ((\"*wkrb-main*\" nil nil nil))""#]];
    assert_oracle_parity_expect(&form, expect);
}

#[test]
fn oracle_restore_plain_split_with_killed_buffer_kept_by_default() {
    return_if_neovm_enable_oracle_proptest_not_set!();

    let form = format!(
        r#"
{STATE}
(let* ((main (get-buffer-create "*wkrb-main*"))
       (b (get-buffer-create "*wkrb-b*"))
       (_ (switch-to-buffer main))
       (w (split-window-below))
       (_ (set-window-buffer w b))
       (cfg (current-window-configuration)))
  (delete-window w)
  (kill-buffer b)
  (set-window-configuration cfg)
  (wkrb-state))
"#
    );
    let expect = expect_test::expect![[
        r#""OK ((\"*wkrb-main*\" nil nil nil) (\"*scratch*\" nil nil nil))""#
    ]];
    assert_oracle_parity_expect(&form, expect);
}

#[test]
fn oracle_restore_function_policy_receives_kept_windows() {
    return_if_neovm_enable_oracle_proptest_not_set!();

    // Dead-buffer window: the final element of the kept entry is nil.
    let form = format!(
        r#"
{STATE}
(defun wkrb-seen (seen)
  (list (car seen)
        (mapcar (lambda (e)
                  (list (and (windowp (car e)) t)
                        (and (bufferp (nth 1 e)) t)
                        (buffer-name (nth 1 e))
                        (integerp (nth 2 e))
                        (integerp (nth 3 e))
                        (nth 4 e)
                        (nth 5 e)
                        (window-live-p (car e))))
                (nth 1 seen))
        (nth 2 seen)))
(let* ((main (get-buffer-create "*wkrb-main*"))
       (side (get-buffer-create "*wkrb-side*"))
       (_ (switch-to-buffer main))
       (w (display-buffer-in-side-window
           side '((side . bottom) (dedicated . t) (inhibit-same-window . t))))
       (cfg (current-window-configuration))
       (seen nil))
  (delete-window w)
  (kill-buffer side)
  (let ((window-restore-killed-buffer-windows
         (lambda (frame kept kind) (setq seen (list (framep frame) kept kind)))))
    (set-window-configuration cfg))
  (list (wkrb-seen seen)
        (wkrb-state)))
"#
    );
    let expect = expect_test::expect![[
        r#""OK ((t ((t t nil t t t nil t)) configuration) ((\"*wkrb-main*\" nil nil nil) (\"*scratch*\" bottom 0 nil)))""#
    ]];
    assert_oracle_parity_expect(&form, expect);

    // A plain split with a killed buffer: kept list entry has dedicated nil.
    let form = format!(
        r#"
{STATE}
(defun wkrb-seen (seen)
  (list (car seen)
        (mapcar (lambda (e)
                  (list (and (windowp (car e)) t)
                        (and (bufferp (nth 1 e)) t)
                        (buffer-name (nth 1 e))
                        (integerp (nth 2 e))
                        (integerp (nth 3 e))
                        (nth 4 e)
                        (nth 5 e)
                        (window-live-p (car e))))
                (nth 1 seen))
        (nth 2 seen)))
(let* ((main (get-buffer-create "*wkrb-main*"))
       (b (get-buffer-create "*wkrb-b*"))
       (_ (switch-to-buffer main))
       (w (split-window-below))
       (_ (set-window-buffer w b))
       (cfg (current-window-configuration))
       (seen nil))
  (delete-window w)
  (kill-buffer b)
  (let ((window-restore-killed-buffer-windows
         (lambda (frame kept kind) (setq seen (list (framep frame) kept kind)))))
    (set-window-configuration cfg))
  (list (wkrb-seen seen)
        (wkrb-state)))
"#
    );
    let expect = expect_test::expect![[
        r#""OK ((t ((t t nil t t nil nil t)) configuration) ((\"*wkrb-main*\" nil nil nil) (\"*scratch*\" nil nil nil)))""#
    ]];
    assert_oracle_parity_expect(&form, expect);
}

#[test]
fn oracle_restore_policy_delete_symbol_is_functionp_in_gnu() {
    return_if_neovm_enable_oracle_proptest_not_set!();

    // GNU checks `FUNCTIONP` before `EQ value 'delete`; `delete` is fboundp,
    // so the value takes the function branch (and the call is a safe one
    // whose error leaves the window alive).
    let form = format!(
        r#"
{STATE}
(let* ((main (get-buffer-create "*wkrb-main*"))
       (side (get-buffer-create "*wkrb-side*"))
       (_ (switch-to-buffer main))
       (w (display-buffer-in-side-window
           side '((side . bottom) (dedicated . t) (inhibit-same-window . t))))
       (cfg (current-window-configuration))
       (seen nil))
  (delete-window w)
  (kill-buffer side)
  (let ((window-restore-killed-buffer-windows 'delete))
    (set-window-configuration cfg))
  (list (functionp 'delete)
        (length (wkrb-state))
        (window-parameter (window-with-parameter 'window-side 'bottom)
                          'window-side)))
"#
    );
    let expect = expect_test::expect![[r#""OK (t 2 bottom)""#]];
    assert_oracle_parity_expect(&form, expect);
}

#[test]
fn oracle_restore_function_policy_kept_list_order_matches_gnu() {
    return_if_neovm_enable_oracle_proptest_not_set!();

    // GNU conses each kept entry onto `kept_windows` while scanning the
    // saved tree (`src/window.c:7961`), so the list is in reverse scan order.
    // The two windows are distinguished by their saved dedicated values.
    let form = r#"
(let* ((main (get-buffer-create "*wkrb-main*"))
       (a (get-buffer-create "*wkrb-a*"))
       (b (get-buffer-create "*wkrb-b*"))
       (_ (switch-to-buffer main))
       (wa (split-window-below))
       (_ (set-window-buffer wa a))
       (_ (progn (with-current-buffer a (insert "aaaaaaaaa\n"))
                 (set-window-dedicated-p wa t)
                 (set-window-start wa 5) (set-window-point wa 5)))
       (wb (split-window-right))
       (_ (set-window-buffer wb b))
       (_ (progn (with-current-buffer b (insert "bbbbbbbbbbbbbbbbbbbbb\n"))
                 (set-window-dedicated-p wb 'foo)
                 (set-window-start wb 10) (set-window-point wb 12)))
       (cfg (current-window-configuration))
       (seen nil))
  (delete-window wb)
  (delete-window wa)
  (kill-buffer a)
  (kill-buffer b)
  (let ((window-restore-killed-buffer-windows
         (lambda (frame kept kind) (setq seen (list kept kind)))))
    (set-window-configuration cfg))
  (list (mapcar (lambda (e) (list (nth 4 e) (nth 2 e) (nth 3 e))) (car seen))
        (cadr seen)))
"#;
    let expect = expect_test::expect![[r#""OK (((t 5 5) (foo 10 12)) configuration)""#]];
    assert_oracle_parity_expect(form, expect);
}
