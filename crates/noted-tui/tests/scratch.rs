mod common;
use noted_tui::{Msg, ViewId, app, keymap};

#[test]
fn scratch() {
    let fixture = std::env::var("FX").unwrap_or("store-v12".into());
    let view = std::env::var("VIEW").unwrap_or("board".into());
    let keys = std::env::var("KEYS").unwrap_or_default();
    let (w, h): (u16, u16) = {
        let v = std::env::var("SIZE").unwrap_or("160x45".into());
        let (a, b) = v.split_once('x').unwrap();
        (a.parse().unwrap(), b.parse().unwrap())
    };
    let (mut s, store, _d) = common::fixture(&fixture);
    s.shared.size = (w, h);
    if view == "board" {
        app::drive(&mut s, &store, [Msg::Go(ViewId::Board)]);
    } else {
        let id = s.shared.index.resolve(&view).unwrap();
        app::drive(&mut s, &store, [Msg::OpenItem(id)]);
    }
    for k in keys.split(',').filter(|k| !k.is_empty()) {
        app::drive(&mut s, &store, [Msg::Key(keymap::press(k).unwrap())]);
    }
    match std::env::var("MODE").as_deref() {
        Ok("plain") => s.shared.theme.no_color = true,
        Ok("ascii") => s.shared.theme.ascii = true,
        _ => {}
    }
    println!("{}", app::render_to_string(&s, w, h));
}
