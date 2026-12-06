//! Non-blocking host file dialogs polled from [`CadApp::logic`](crate::CadApp::logic).
//!
//! When [`Services::file_dialog`](crate::Services::file_dialog) is set, pick actions start the
//! dialog and run their follow-up closure once the receiver answers on a later frame. When it is
//! absent, callers fall back to the synchronous `pick_*` hooks.

use std::sync::mpsc::{Receiver, TryRecvError};

use serde_json::Value;

use crate::{CadApp, Services};

/// File dialog request sent to an asynchronous host (`Services::file_dialog`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileDialogRequest {
    Open,
    Save { suggested: String },
    Lisp { dir: String },
}

/// Answer delivered by an asynchronous host file dialog: a chosen path (`Some`), cancellation
/// (`None`), or an error message (`Err`).
pub type FileDialogAnswer = Result<Option<String>, String>;

pub(crate) type FollowUp = Box<dyn FnOnce(&mut CadApp, String) -> Result<Value, String>>;

pub(crate) struct Pending {
    rx: Receiver<FileDialogAnswer>,
    on_pick: FollowUp,
}

impl Services {
    pub(crate) fn can_pick_open(&self) -> bool {
        self.file_dialog.is_some() || self.pick_open.is_some()
    }

    pub(crate) fn can_pick_save(&self) -> bool {
        self.file_dialog.is_some() || self.pick_save.is_some()
    }

    pub(crate) fn can_pick_lisp(&self) -> bool {
        self.file_dialog.is_some() || self.pick_lisp.is_some()
    }
}

impl CadApp {
    /// Start an asynchronous file dialog when `Services::file_dialog` is set, or run the matching
    /// synchronous picker immediately.
    pub(crate) fn pick_file_dialog(
        &mut self,
        request: FileDialogRequest,
        on_pick: impl FnOnce(&mut CadApp, String) -> Result<Value, String> + 'static,
    ) -> Result<Value, String> {
        if let Some(dialog) = self.services.file_dialog.as_ref() {
            if self.pending_file_dialog.is_some() {
                let msg = "A file dialog is already open.".to_string();
                self.session.echo(msg.clone());
                self.set_status(msg);
                return Ok(Value::Null);
            }
            let rx = dialog(request);
            self.pending_file_dialog = Some(Pending { rx, on_pick: Box::new(on_pick) });
            return Ok(Value::Null);
        }
        let picked = match &request {
            FileDialogRequest::Open => self.services.pick_open.as_ref().and_then(|f| f()),
            FileDialogRequest::Save { suggested } => self.services.pick_save.as_ref().and_then(|f| f(suggested)),
            FileDialogRequest::Lisp { dir } => self.services.pick_lisp.as_ref().and_then(|f| f(dir)),
        };
        if let Some(path) = picked {
            return on_pick(self, path);
        }
        Ok(Value::Null)
    }

    /// Consume a finished host file dialog response if one is ready.
    pub(crate) fn poll_file_dialog(&mut self) {
        let Some(pending) = self.pending_file_dialog.take() else {
            return;
        };
        match pending.rx.try_recv() {
            Ok(Ok(Some(path))) => {
                if let Err(err) = (pending.on_pick)(self, path) {
                    self.session.echo(err.clone());
                    self.set_status(err);
                }
            }
            Ok(Ok(None)) | Err(TryRecvError::Disconnected) => {}
            Ok(Err(error)) => {
                self.session.echo(error.clone());
                self.set_status(error);
            }
            Err(TryRecvError::Empty) => {
                self.pending_file_dialog = Some(pending);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::mpsc;

    use cadcraft_engine::Session;
    use cadcraft_engine::cmd::file::{IoHooks, io, set_io};
    use cadcraft_engine::doc::Drawing;
    use serde_json::{Value, json};

    use crate::{CadApp, FileDialogAnswer, FileDialogRequest, Services};

    type Responder = Rc<RefCell<Option<mpsc::Sender<FileDialogAnswer>>>>;

    fn app_with_async_dialog() -> (CadApp, Rc<RefCell<Vec<FileDialogRequest>>>, Responder) {
        let requests = Rc::new(RefCell::new(Vec::new()));
        let sender: Responder = Rc::new(RefCell::new(None));
        let req_log = Rc::clone(&requests);
        let sender_slot = Rc::clone(&sender);
        let services = Services {
            file_dialog: Some(Box::new(move |req| {
                req_log.borrow_mut().push(req);
                let (tx, rx) = mpsc::channel();
                *sender_slot.borrow_mut() = Some(tx);
                rx
            })),
            ..Services::default()
        };
        (CadApp::new(Session::new(), services), requests, sender)
    }

    fn send_answer(sender: &Responder, answer: FileDialogAnswer) {
        if let Some(tx) = sender.borrow_mut().take() {
            let _ = tx.send(answer);
        }
    }

    #[test]
    fn async_open_save_export_and_cancel_do_not_block_and_run_follow_up_on_poll() {
        set_io(IoHooks {
            read: |_, _| Ok(Drawing::new_metric()),
            write: |_, _| Ok(b"plain".to_vec()),
            plot: Some(|_, _, _| Ok(b"%PDF-1.4 test".to_vec())),
        });
        let dir = std::env::temp_dir().join(format!("cadcraft-async-file-dialog-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(std::fs::create_dir_all(&dir).is_ok());

        let (mut app, requests, sender) = app_with_async_dialog();
        let ctx = egui::Context::default();

        // Save As: returns immediately without blocking, saves only when polled with path.
        assert!(app.run("ui.saveas", Value::Null).is_ok());
        assert_eq!(requests.borrow().as_slice(), &[FileDialogRequest::Save { suggested: "Drawing1.dwg".into() }]);
        let saved_path = dir.join("AsyncOut.dxf");
        let _ = std::fs::write(&saved_path, b"");
        send_answer(&sender, Ok(Some(saved_path.to_string_lossy().into_owned())));
        app.logic(&ctx);
        assert_eq!(app.session.state().ok().and_then(|s| s.path.as_deref()), Some(saved_path.to_string_lossy().as_ref()));

        // Cancel leaves state untouched.
        app.start("import");
        assert_eq!(requests.borrow().last(), Some(&FileDialogRequest::Open));
        let before_count = app.session.docs.len();
        send_answer(&sender, Ok(None));
        app.logic(&ctx);
        assert_eq!(app.session.docs.len(), before_count);

        // Export PDF preserves plot command and writes on answer.
        if io().and_then(|h| h.plot).is_some() {
            let pdf_path = dir.join("PlotOut.pdf");
            app.start("exportpdf");
            assert_eq!(requests.borrow().last(), Some(&FileDialogRequest::Save { suggested: "AsyncOut.pdf".into() }));
            send_answer(&sender, Ok(Some(pdf_path.to_string_lossy().into_owned())));
            app.logic(&ctx);
            assert!(std::fs::read(&pdf_path).is_ok_and(|b| b.starts_with(b"%PDF")));
        }

        // APPLOAD sends Lisp { dir } request and updates last_lisp_dir.
        let lisp_path = dir.join("async_cmd.lsp");
        let _ = std::fs::write(&lisp_path, "(defun c:ashello () (princ \"ok\") (princ))");
        app.cmdline("appload");
        assert_eq!(requests.borrow().last(), Some(&FileDialogRequest::Lisp { dir: String::new() }));
        send_answer(&sender, Ok(Some(lisp_path.to_string_lossy().into_owned())));
        app.logic(&ctx);
        assert_eq!(app.ui.last_lisp_dir.as_deref(), Some(dir.to_string_lossy().as_ref()));

        // Error from host picker surfaces in status & log.
        app.start("open");
        send_answer(&sender, Err("picker permission denied".into()));
        app.logic(&ctx);
        assert!(app.status.as_ref().is_some_and(|(s, _)| s.contains("picker permission denied")));
        assert!(app.session.log.iter().any(|l| l.contains("picker permission denied")));

        // Verify plot_params closure compatibility with pick_file_dialog.
        app.start("open");
        let _ = app.run("dsettings", json!({}));
        send_answer(&sender, Ok(None));
        app.logic(&ctx);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
