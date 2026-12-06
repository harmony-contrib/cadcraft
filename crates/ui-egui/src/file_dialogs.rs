//! Non-blocking host file dialogs polled from [`CadApp::logic`](crate::CadApp::logic).
//!
//! When [`Services::file_dialog`](crate::Services::file_dialog) is set, pick actions start the
//! dialog and run their follow-up closure once the receiver answers on a later frame. When it is
//! absent, desktop hosts use [`Services::start_pick`] or the synchronous `pick_*` hooks.

use crate::{Pick, Services};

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

    /// Use the embedding receiver for the dialogs it supports, or the desktop callback.
    pub(crate) fn start_dialog(&self, pick: &Pick) -> Option<std::sync::mpsc::Receiver<FileDialogAnswer>> {
        if let Some(dialog) = &self.file_dialog {
            let request = match pick {
                Pick::Open => Some(FileDialogRequest::Open),
                Pick::Save(name) => Some(FileDialogRequest::Save { suggested: name.clone() }),
                Pick::Lisp(dir) => Some(FileDialogRequest::Lisp { dir: dir.clone() }),
                Pick::Pgp(_) => None,
            };
            if let Some(request) = request {
                return Some(dialog(request));
            }
        }

        let start = self.start_pick.as_ref()?;
        let (tx, answer) = std::sync::mpsc::channel();
        start(
            pick.clone(),
            Box::new(move |path| {
                let _ = tx.send(Ok(path));
            }),
        );
        Some(answer)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::mpsc;

    use cadcraft_engine::Session;
    use serde_json::Value;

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
    fn async_dialog_polls_follow_up_guards_duplicates_and_handles_cancel_and_error() {
        let dir = std::env::temp_dir().join(format!("cadcraft-async-file-dialog-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(std::fs::create_dir_all(&dir).is_ok());

        let (mut app, requests, sender) = app_with_async_dialog();
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);

        // 1. Custom follow-up runs only after poll receives Some(path).
        let chosen: Rc<RefCell<Option<String>>> = Rc::default();
        let chosen_slot = Rc::clone(&chosen);
        assert!(
            app.pick_then(crate::Pick::Save("Drawing1.dxf".into()), move |_, path| {
                *chosen_slot.borrow_mut() = Some(path);
                Ok(Value::Null)
            })
            .is_some_and(|r| r.is_ok())
        );
        assert_eq!(requests.borrow().as_slice(), &[FileDialogRequest::Save { suggested: "Drawing1.dxf".into() }]);
        app.logic(&ctx);
        assert!(chosen.borrow().is_none(), "pending dialog must not block or fire early");

        // Duplicate dialog request is rejected cleanly while open.
        app.start("import");
        assert!(app.status.as_ref().is_some_and(|(s, _)| s.contains("already open")));
        assert_eq!(requests.borrow().len(), 1);

        send_answer(&sender, Ok(Some("/tmp/Picked.dxf".into())));
        app.logic(&ctx);
        assert_eq!(chosen.borrow().as_deref(), Some("/tmp/Picked.dxf"));

        // 2. Cancel leaves state untouched.
        app.start("import");
        assert_eq!(requests.borrow().last(), Some(&FileDialogRequest::Open));
        let before_count = app.session.docs.len();
        send_answer(&sender, Ok(None));
        app.logic(&ctx);
        assert_eq!(app.session.docs.len(), before_count);

        // 3. APPLOAD sends Lisp { dir } request and updates last_lisp_dir.
        let lisp_path = dir.join("async_cmd.lsp");
        let _ = std::fs::write(&lisp_path, "(defun c:ashello () (princ \"ok\") (princ))");
        app.cmdline("appload");
        assert_eq!(requests.borrow().last(), Some(&FileDialogRequest::Lisp { dir: String::new() }));
        send_answer(&sender, Ok(Some(lisp_path.to_string_lossy().into_owned())));
        app.logic(&ctx);
        assert_eq!(app.ui.last_lisp_dir.as_deref(), Some(dir.to_string_lossy().as_ref()));

        // 4. Error from host picker surfaces in status & log.
        app.start("open");
        send_answer(&sender, Err("picker permission denied".into()));
        app.logic(&ctx);
        assert!(app.status.as_ref().is_some_and(|(s, _)| s.contains("picker permission denied")));
        assert!(app.session.log.iter().any(|l| l.contains("picker permission denied")));

        // 5. Verify disconnected channel clears pending cleanly.
        app.start("open");
        drop(sender.borrow_mut().take());
        app.logic(&ctx);
        assert!(app.pending_pick.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
