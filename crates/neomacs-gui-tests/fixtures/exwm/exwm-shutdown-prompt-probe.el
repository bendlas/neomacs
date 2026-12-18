;;; exwm-shutdown-prompt-probe.el --- shutdown prompt under EXWM -*- lexical-binding: t; -*-

;;; Commentary:

;; Interactive companion probe for the EXWM shutdown prompt (EXWM's
;; `exwm--confirm-kill-emacs', a `yes-or-no-p' in the minibuffer) while a
;; managed X client still exists.
;;
;; EXWM starts on the initial frame and launches xterm through the same
;; `start-process-shell-command' path as its `s-&' binding.  The probe then
;; publishes `READY' and logs every observable step of the shutdown prompt:
;;
;;   PROMPT-SETUP        `minibuffer-setup-hook' entered a prompt
;;   EXWM-MINIBUF-HOOK-* the state `exwm-input--on-minibuffer-setup' observed
;;   EXWM-UPDATE-FOCUS-* EXWM's focus timer running
;;   X-FOCUS-FRAME-*     `x-focus-frame' calls EXWM made
;;   YES-OR-NO-P-ENTER   `yes-or-no-p' was asked (and its prompt)
;;   YES-OR-NO-P-RETURN  `yes-or-no-p' returned the answer
;;   PROMPT-EXIT         the prompt's minibuffer exited
;;   KILL-HOOK           `kill-emacs-hook' ran
;;
;; The Rust harness drives the keys: `s-r' (line-mode on the xterm),
;; `C-x C-c' (save-buffers-kill-terminal), then the prompts' answers.

;;; Code:

(let ((dir (file-name-directory (or load-file-name buffer-file-name))))
  (load (expand-file-name "exwm-harness-lib" dir)))

(exwm-harness-load-path)
(require 'exwm)

(defvar exsp--out (getenv "EXWM_SHUTDOWN_PROMPT_OUT")
  "File where the probe appends log lines.")

(defun exsp--log (fmt &rest args)
  "Append a timestamped formatted line to the probe log and stdout."
  (let ((line (concat (format "[%.3f] " (float-time))
                      (apply #'format fmt args) "\n")))
    (when exsp--out
      ;; Some prompts run inside `with-current-buffer-window' with
      ;; `standard-output' bound to a read-only "*Process List*"; the log
      ;; file write must not depend on the buffer that is current.
      (let ((inhibit-read-only t))
        (write-region line nil exsp--out t 'silent)))
    ;; Likewise, only echo to stdout when nothing else owns it.
    (when (memq standard-output '(t nil))
      (princ line)
      (flush-standard-output))))

(defun exsp--focus-state ()
  "Return a list describing the current Emacs/X focus state."
  (list :selected-window (selected-window)
        :prompt (ignore-errors
                  (with-current-buffer (window-buffer (active-minibuffer-window))
                    (buffer-substring-no-properties (point-min) (point-max))))
        :selected-window-buffer (and (window-live-p (selected-window))
                                     (buffer-name (window-buffer (selected-window))))
        :active-minibuffer-window (active-minibuffer-window)
        :minibuffer-selected-window (ignore-errors (minibuffer-selected-window))
        :minibuffer-depth (ignore-errors (minibuffer-depth))
        :minibufferp (and (window-live-p (selected-window))
                          (window-minibuffer-p (selected-window)))
        :frame-selected-window (frame-selected-window)))

(defun exsp--install ()
  "Install logging advice and hooks."
  ;; The prompt: minibuffer-setup-hook runs before EXWM's own hook when
  ;; prepended, so log both sides of the setup.
  (add-hook 'minibuffer-setup-hook #'exsp--on-minibuffer-setup)
  (add-hook 'minibuffer-exit-hook #'exsp--on-minibuffer-exit)
  (advice-add 'exwm-input--on-minibuffer-setup :around #'exsp--around-exwm-minibuf-setup)
  (advice-add 'exwm-input--update-focus :around #'exsp--around-exwm-update-focus)
  (advice-add 'x-focus-frame :around #'exsp--around-x-focus-frame)
  (add-hook 'kill-emacs-hook #'exsp--on-kill-emacs-hook))

(defun exsp--on-minibuffer-setup ()
  "Log the state when the prompt's minibuffer is set up."
  (exsp--log "PROMPT-SETUP %S" (exsp--focus-state)))

(defun exsp--on-minibuffer-exit ()
  "Log the state when the prompt's minibuffer exits."
  (exsp--log "PROMPT-EXIT %S last-command=%S this-command=%S last-repeatable-command=%S"
             (exsp--focus-state) last-command this-command
             (and (boundp 'last-repeatable-command) last-repeatable-command)))

(defun exsp--around-yes-or-no-p (orig &rest args)
  "Log each yes-or-no-p entry and outcome."
  (exsp--log "YES-OR-NO-P-ENTER %S" (car args))
  (condition-case err
      (let ((result (apply orig args)))
        (exsp--log "YES-OR-NO-P-RETURN %S" result)
        result)
    (error (exsp--log "YES-OR-NO-P-ERROR %S" err)
           (signal (car err) (cdr err)))))

(defun exsp--around-exwm-minibuf-setup (orig &rest args)
  "Log what EXWM's minibuffer setup hook sees and what it does."
  (exsp--log "EXWM-MINIBUF-HOOK-ENTER selected=%S active-minibuf=%S exwm-terminal-p=%S selected-input-mode=%S"
             (selected-window)
             (active-minibuffer-window)
             (ignore-errors (exwm--terminal-p))
             (and (boundp 'exwm--selected-input-mode) exwm--selected-input-mode))
  (let ((result (apply orig args)))
    (exsp--log "EXWM-MINIBUF-HOOK-DONE input-mode=%S"
               (and (boundp 'exwm--input-mode) exwm--input-mode))
    result))

(defun exsp--around-exwm-update-focus (orig &rest args)
  "Log EXWM's focus update: which window, and what it decided."
  (exsp--log "EXWM-UPDATE-FOCUS window=%S buffer=%S selected=%S"
             (car args)
             (and (car args) (window-live-p (car args))
                  (buffer-name (window-buffer (car args))))
             (selected-window))
  (let ((result (apply orig args)))
    (exsp--log "EXWM-UPDATE-FOCUS-DONE")
    result))

(defun exsp--around-x-focus-frame (orig &rest args)
  "Log each x-focus-frame call and its outcome."
  (exsp--log "X-FOCUS-FRAME frame=%S no-activate=%S" (car args) (cadr args))
  (let ((result (apply orig args)))
    (exsp--log "X-FOCUS-FRAME-DONE")
    result))

(defun exsp--on-kill-emacs-hook ()
  "Log the kill-emacs hook while the process is shutting down."
  (exsp--log "KILL-HOOK"))

(defun exsp--start ()
  "Start EXWM, publish READY, launch xterm and install the probe logging."
  (condition-case err
      (progn
        (setq exwm-workspace-number 1)
        (setq exwm-input-global-keys
              `(([?\s-r] . exwm-reset)
                ([?\s-&] . (lambda (command)
                             (interactive (list (read-shell-command "$ ")))
                             (start-process-shell-command command nil command)))))
        (exsp--install)
        (advice-add 'yes-or-no-p :around #'exsp--around-yes-or-no-p)
        (exwm-wm-mode 1)
        (let ((deadline (+ (float-time) 15)))
          (while (and (< (float-time) deadline)
                      (not (and (boundp 'exwm--root) exwm--root)))
            (sleep-for 0.1)))
        (unless (and (boundp 'exwm--root) exwm--root)
          (error "EXWM did not initialize"))
        ;; A modified visiting buffer adds the "Save file ...?" prompt
        ;; between EXWM's prompt and the active-process prompt (the "two
        ;; conditions").  `EXWM_SHUTDOWN_PROMPT_UNSAVED' enables it.
        (when (getenv "EXWM_SHUTDOWN_PROMPT_UNSAVED")
          (with-current-buffer (get-buffer-create "unsaved-shutdown.txt")
            (insert "unsaved shutdown probe\n")
            (setq buffer-file-name
                  (expand-file-name (concat (make-temp-file "exwm-shutdown-unsaved-") ".txt")))
            (set-buffer-modified-p t)))
        ;; A second frame models the multi-monitor / second-frame setup whose
        ;; minibuffer window receives the prompt after a frame switch.
        ;; `EXWM_SHUTDOWN_PROMPT_SECOND_FRAME' enables it.
        (when (getenv "EXWM_SHUTDOWN_PROMPT_SECOND_FRAME")
          (run-with-timer
           0.5 nil
           (lambda ()
             (let ((frame (make-frame '((name . "exwm-shutdown-second")))))
               (exsp--log "SECOND-FRAME %S live=%S" frame (frame-live-p frame))))))
        (exsp--log "READY")
        (start-process-shell-command
         "exwm-shutdown-xterm" nil "exec xterm -title exwm-shutdown-xterm"))
    (error
     (exsp--log "HARNESS-RESULT: exwm-shutdown-prompt FAIL: %S" err)
     (kill-emacs 1))))

(run-with-timer 0.5 nil #'exsp--start)

(provide 'exwm-shutdown-prompt-probe)
;;; exwm-shutdown-prompt-probe.el ends here
