use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc;

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, set_io, set_write_as};
use cadcraft_engine::doc::Drawing;
use cadcraft_ui_egui::{CadApp, FileDialogAnswer, FileDialogRequest, Services};
use serde_json::Value;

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
fn async_saveas_and_exportpdf_do_not_block_and_write_on_poll() {
    set_io(IoHooks {
        read: |_, _| Ok(Drawing::new_metric()),
        write: |_, _| Ok(b"plain".to_vec()),
        plot: Some(|_, _, _| Ok(b"%PDF-1.4 test".to_vec())),
    });
    set_write_as(|_, _, _| Ok(b"plain".to_vec()));

    let dir = std::env::temp_dir().join(format!("cadcraft-async-it-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(std::fs::create_dir_all(&dir).is_ok());

    let (mut app, requests, sender) = app_with_async_dialog();
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);

    // Save As starts asynchronously and writes only once polled with path.
    assert!(app.run("ui.saveas", Value::Null).is_ok());
    assert_eq!(requests.borrow().as_slice(), &[FileDialogRequest::Save { suggested: "Drawing1.dxf".into() }]);
    let original = app.session.active;
    let other = app.session.new_drawing(true);
    assert_ne!(other, original);
    let saved_path = dir.join("AsyncOut.dxf");
    send_answer(&sender, Ok(Some(saved_path.to_string_lossy().into_owned())));
    app.logic(&ctx);
    assert_eq!(app.session.state().ok().and_then(|s| s.path.as_deref()), Some(saved_path.to_string_lossy().as_ref()));
    assert_eq!(app.session.active, original);
    assert!(app.session.docs.get(other).is_some_and(|s| s.path.is_none()));
    assert!(saved_path.exists());

    // Export PDF asks asynchronously, writes on poll, and preserves the active drawing path.
    let pdf_path = dir.join("PlotOut.pdf");
    app.start("exportpdf");
    assert_eq!(requests.borrow().last(), Some(&FileDialogRequest::Save { suggested: "AsyncOut.pdf".into() }));
    send_answer(&sender, Ok(Some(pdf_path.to_string_lossy().into_owned())));
    app.logic(&ctx);
    assert!(std::fs::read(&pdf_path).is_ok_and(|b| b.starts_with(b"%PDF")));
    assert_eq!(app.session.state().ok().and_then(|s| s.path.as_deref()), Some(saved_path.to_string_lossy().as_ref()));

    // Cancel and error paths clear state cleanly.
    app.start("import");
    send_answer(&sender, Ok(None));
    app.logic(&ctx);

    app.start("open");
    send_answer(&sender, Err("picker denied".into()));
    app.logic(&ctx);
    assert!(app.status.as_ref().is_some_and(|(s, _)| s.contains("picker denied")));

    let _ = std::fs::remove_dir_all(&dir);
}
