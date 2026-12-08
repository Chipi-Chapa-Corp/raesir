use super::{TrayCommand, TrayRow, TrayState, build_rows, icon_rgba, show_hide_label};
use futures::channel::mpsc::UnboundedSender;
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering},
        mpsc,
    },
    thread::JoinHandle,
};
use zbus::{
    blocking::{Connection, Proxy},
    interface,
    object_server::SignalEmitter,
    zvariant::{ObjectPath, OwnedValue, Str, Value},
};

const SNI_PATH: &str = "/StatusNotifierItem";
const MENU_PATH: &str = "/MenuBar";
const SHOW_HIDE_ID: i32 = 100;
const QUIT_ID: i32 = 101;
const SEPARATOR_ID: i32 = 99;
const RECENT_ID_BASE: i32 = 10;

fn escape_label(text: &str) -> String {
    text.replace('_', "__")
}

fn icon_pixmaps() -> Vec<(i32, i32, Vec<u8>)> {
    [32u32, 64u32]
        .into_iter()
        .map(|size| {
            let (w, h, rgba) = icon_rgba(size);
            let mut argb = Vec::with_capacity(rgba.len());
            for px in rgba.chunks_exact(4) {
                argb.extend_from_slice(&[px[3], px[0], px[1], px[2]]);
            }
            (w as i32, h as i32, argb)
        })
        .collect()
}

struct StatusNotifierItem {
    tx: UnboundedSender<TrayCommand>,
    pixmaps: Vec<(i32, i32, Vec<u8>)>,
}

#[interface(name = "org.kde.StatusNotifierItem")]
impl StatusNotifierItem {
    #[zbus(property)]
    fn category(&self) -> &'static str {
        "ApplicationStatus"
    }

    #[zbus(property)]
    fn id(&self) -> &'static str {
        raesir_backend::storage::APP_ID
    }

    #[zbus(property)]
    fn title(&self) -> &'static str {
        "Raesir"
    }

    #[zbus(property)]
    fn status(&self) -> &'static str {
        "Active"
    }

    #[zbus(property)]
    fn window_id(&self) -> i32 {
        0
    }

    #[zbus(property)]
    fn icon_name(&self) -> &'static str {
        ""
    }

    #[zbus(property)]
    fn icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> {
        self.pixmaps.clone()
    }

    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn menu(&self) -> ObjectPath<'static> {
        ObjectPath::from_static_str_unchecked(MENU_PATH)
    }

    #[zbus(property)]
    fn tool_tip(&self) -> (String, Vec<(i32, i32, Vec<u8>)>, String, String) {
        (String::new(), Vec::new(), "Raesir".into(), String::new())
    }

    fn activate(&self, _x: i32, _y: i32) {
        let _ = self.tx.unbounded_send(TrayCommand::Toggle);
    }

    fn secondary_activate(&self, _x: i32, _y: i32) {}

    fn context_menu(&self, _x: i32, _y: i32) {}

    fn scroll(&self, _delta: i32, _orientation: &str) {}
}

type MenuNode = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);

struct DbusMenu {
    state: Arc<Mutex<TrayState>>,
    tx: UnboundedSender<TrayCommand>,
    revision: Arc<AtomicU32>,
}

impl DbusMenu {
    fn snapshot_entries(&self) -> Vec<(i32, TrayRow)> {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let mut recent_idx = 0i32;
        build_rows(&state)
            .into_iter()
            .map(|row| {
                let id = match &row {
                    TrayRow::Recent { .. } => {
                        let id = RECENT_ID_BASE + recent_idx;
                        recent_idx += 1;
                        id
                    }
                    TrayRow::Separator => SEPARATOR_ID,
                    TrayRow::ShowHide { .. } => SHOW_HIDE_ID,
                    TrayRow::Quit => QUIT_ID,
                };
                (id, row)
            })
            .collect()
    }

    fn row_properties(row: &TrayRow) -> HashMap<String, OwnedValue> {
        let mut props = HashMap::new();
        let str_val = |s: &str| OwnedValue::try_from(Value::from(Str::from(s))).unwrap();
        let bool_val = |b: bool| OwnedValue::from(b);
        match row {
            TrayRow::Recent { title, .. } => {
                props.insert("label".into(), str_val(&escape_label(title)));
                props.insert("enabled".into(), bool_val(true));
                props.insert("visible".into(), bool_val(true));
            }
            TrayRow::Separator => {
                props.insert("type".into(), str_val("separator"));
                props.insert("visible".into(), bool_val(true));
            }
            TrayRow::ShowHide { window_open } => {
                props.insert("label".into(), str_val(show_hide_label(*window_open)));
                props.insert("enabled".into(), bool_val(true));
                props.insert("visible".into(), bool_val(true));
            }
            TrayRow::Quit => {
                props.insert("label".into(), str_val("Quit"));
                props.insert("icon-name".into(), str_val("application-exit"));
                props.insert("enabled".into(), bool_val(true));
                props.insert("visible".into(), bool_val(true));
            }
        }
        props
    }
}

#[interface(name = "com.canonical.dbusmenu")]
impl DbusMenu {
    #[zbus(property)]
    fn version(&self) -> u32 {
        3
    }

    #[zbus(property)]
    fn status(&self) -> &'static str {
        "normal"
    }

    #[zbus(property)]
    fn text_direction(&self) -> &'static str {
        "ltr"
    }

    #[zbus(property)]
    fn icon_theme_path(&self) -> Vec<String> {
        Vec::new()
    }

    fn get_layout(
        &self,
        parent_id: i32,
        _recursion_depth: i32,
        _property_names: Vec<String>,
    ) -> (u32, MenuNode) {
        let revision = self.revision.load(Ordering::Relaxed);
        let entries = self.snapshot_entries();
        if parent_id != 0 {
            if let Some((_, row)) = entries.iter().find(|(id, _)| *id == parent_id) {
                return (revision, (parent_id, Self::row_properties(row), Vec::new()));
            }
            return (revision, (parent_id, HashMap::new(), Vec::new()));
        }
        let children = entries
            .into_iter()
            .filter_map(|(id, row)| {
                let node: MenuNode = (id, Self::row_properties(&row), Vec::new());
                OwnedValue::try_from(Value::from(node)).ok()
            })
            .collect();
        let mut root_props = HashMap::new();
        root_props.insert(
            "children-display".into(),
            OwnedValue::try_from(Value::from(Str::from("submenu"))).unwrap(),
        );
        (revision, (0, root_props, children))
    }

    fn get_group_properties(
        &self,
        ids: Vec<i32>,
        _property_names: Vec<String>,
    ) -> Vec<(i32, HashMap<String, OwnedValue>)> {
        let entries = self.snapshot_entries();
        ids.into_iter()
            .filter_map(|id| {
                entries
                    .iter()
                    .find(|(entry_id, _)| *entry_id == id)
                    .map(|(_, row)| (id, Self::row_properties(row)))
            })
            .collect()
    }

    fn get_property(&self, id: i32, name: String) -> zbus::fdo::Result<OwnedValue> {
        let entries = self.snapshot_entries();
        let Some((_, row)) = entries.iter().find(|(entry_id, _)| *entry_id == id) else {
            return Err(zbus::fdo::Error::Failed("Unknown menu item".into()));
        };
        Self::row_properties(row)
            .remove(&name)
            .ok_or_else(|| zbus::fdo::Error::Failed("Unknown menu property".into()))
    }

    fn event(&self, id: i32, event_id: String, _data: OwnedValue, _timestamp: u32) {
        if event_id != "clicked" {
            return;
        }
        let entries = self.snapshot_entries();
        if let Some((_, row)) = entries.iter().find(|(entry_id, _)| *entry_id == id) {
            let cmd = match row {
                TrayRow::Recent { key, .. } => TrayCommand::Launch(key.clone()),
                TrayRow::ShowHide { window_open } => {
                    if *window_open {
                        TrayCommand::Toggle
                    } else {
                        TrayCommand::Show
                    }
                }
                TrayRow::Quit => TrayCommand::Quit,
                TrayRow::Separator => return,
            };
            let _ = self.tx.unbounded_send(cmd);
        }
    }

    fn event_group(&self, events: Vec<(i32, String, OwnedValue, u32)>) -> Vec<i32> {
        for (id, event_id, data, timestamp) in events {
            self.event(id, event_id, data, timestamp);
        }
        Vec::new()
    }

    fn about_to_show(&self, _id: i32) -> bool {
        true
    }

    fn about_to_show_group(&self, ids: Vec<i32>) -> (Vec<i32>, Vec<i32>) {
        (ids, Vec::new())
    }

    #[zbus(signal)]
    async fn layout_updated(
        emitter: &SignalEmitter<'_>,
        revision: u32,
        parent: i32,
    ) -> zbus::Result<()>;
}

enum Control {
    Refresh,
    Shutdown,
}

pub struct PlatformTray {
    control: mpsc::Sender<Control>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl PlatformTray {
    pub fn spawn(state: Arc<Mutex<TrayState>>, tx: UnboundedSender<TrayCommand>) -> Option<Self> {
        let (control_tx, control_rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let thread = std::thread::Builder::new()
            .name("raesir-tray".into())
            .spawn(move || run_sni(state, tx, control_rx, ready_tx))
            .ok()?;
        match ready_rx.recv() {
            Ok(true) => Some(Self {
                control: control_tx,
                thread: Mutex::new(Some(thread)),
            }),
            _ => {
                let _ = thread.join();
                None
            }
        }
    }

    pub fn refresh(&self) {
        let _ = self.control.send(Control::Refresh);
    }

    pub fn shutdown(&self) {
        let _ = self.control.send(Control::Shutdown);
        if let Some(thread) = self.thread.lock().unwrap_or_else(|e| e.into_inner()).take() {
            std::thread::spawn(move || {
                let _ = thread.join();
            });
        }
    }
}

impl Drop for PlatformTray {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn run_sni(
    state: Arc<Mutex<TrayState>>,
    tx: UnboundedSender<TrayCommand>,
    control_rx: mpsc::Receiver<Control>,
    ready_tx: mpsc::SyncSender<bool>,
) {
    let revision = Arc::new(AtomicU32::new(1));
    let sni = StatusNotifierItem {
        tx: tx.clone(),
        pixmaps: icon_pixmaps(),
    };
    let menu = DbusMenu {
        state,
        tx,
        revision: revision.clone(),
    };
    let connection = match zbus::blocking::connection::Builder::session()
        .and_then(|b| b.serve_at(SNI_PATH, sni))
        .and_then(|b| b.serve_at(MENU_PATH, menu))
        .and_then(|b| b.build())
    {
        Ok(conn) => conn,
        Err(err) => {
            eprintln!("Raesir tray unavailable: {err}");
            let _ = ready_tx.send(false);
            return;
        }
    };
    let registered = register_with_watcher(&connection);
    if !registered {
        let _ = ready_tx.send(false);
        return;
    }
    let _ = ready_tx.send(true);

    while let Ok(msg) = control_rx.recv() {
        match msg {
            Control::Refresh => {
                let rev = revision.fetch_add(1, Ordering::Relaxed) + 1;
                if let Ok(iface) = connection.object_server().interface::<_, DbusMenu>(MENU_PATH) {
                    let _ = zbus::block_on(DbusMenu::layout_updated(iface.signal_emitter(), rev, 0));
                }
            }
            Control::Shutdown => break,
        }
    }
    drop(connection);
}

fn register_with_watcher(connection: &Connection) -> bool {
    let Some(unique) = connection.unique_name() else {
        return false;
    };
    let Ok(proxy) = Proxy::new(
        connection,
        "org.kde.StatusNotifierWatcher",
        "/StatusNotifierWatcher",
        "org.kde.StatusNotifierWatcher",
    ) else {
        return false;
    };
    let host_registered: bool = proxy
        .get_property("IsStatusNotifierHostRegistered")
        .unwrap_or(false);
    if !host_registered {
        return false;
    }
    proxy
        .call::<_, _, ()>("RegisterStatusNotifierItem", &(unique.as_str(),))
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_underscores_for_dbusmenu_labels() {
        assert_eq!(escape_label("Half_Life"), "Half__Life");
        assert_eq!(escape_label("Portal 2"), "Portal 2");
    }

    #[test]
    fn generates_argb32_icon_pixmaps() {
        let pixmaps = icon_pixmaps();
        assert_eq!(pixmaps.len(), 2);
        assert_eq!((pixmaps[0].0, pixmaps[0].1), (32, 32));
        assert_eq!(pixmaps[0].2.len(), 32 * 32 * 4);
        assert_eq!((pixmaps[1].0, pixmaps[1].1), (64, 64));
        assert_eq!(pixmaps[1].2.len(), 64 * 64 * 4);
    }
}
