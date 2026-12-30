//! Searchable, grouped shortcut table with reusable AppKit cells.

use super::{
    Object, Settings, accessible, add, assign, context, font, frame, label, layout, make, ns, rect,
    snapshot, start_recording, target, title,
};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{DefinedClass, MainThreadOnly, class, define_class, msg_send, sel};
use objc2_app_kit::{
    NSControlTextEditingDelegate, NSTableCellView, NSTableColumn, NSTableColumnResizingOptions,
    NSTableView, NSTableViewColumnAutoresizingStyle, NSTableViewDataSource, NSTableViewDelegate,
    NSView,
};
use objc2_foundation::{NSObject, NSObjectProtocol, NSString};
use serde_json::{Value, json};

const CATEGORIES: [&str; 5] = ["Library", "Tabs", "Navigation", "Panes", "Layout"];

enum Row {
    Category(String),
    Command {
        name: String,
        keys: Vec<String>,
        default: Vec<String>,
    },
    Empty,
}

pub struct ControllerIvars {
    rows: Vec<Row>,
}

define_class!(
    // SAFETY: The settings window retains this main-thread table delegate.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ControllerIvars]
    #[name = "RoamShortcutTableController"]
    pub(super) struct Controller;

    // SAFETY: NSObject supplies the protocol methods.
    unsafe impl NSObjectProtocol for Controller {}
    // SAFETY: The table does not use text editing delegate callbacks.
    unsafe impl NSControlTextEditingDelegate for Controller {}

    // SAFETY: The table callbacks use the AppKit data source signatures.
    unsafe impl NSTableViewDataSource for Controller {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn number_of_rows_in_table_view(&self, _: &NSTableView) -> isize {
            self.ivars().rows.len() as isize
        }
    }

    // SAFETY: The table callbacks return retained AppKit views.
    unsafe impl NSTableViewDelegate for Controller {
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn table_view_view_for_table_column_row(
            &self, table: &NSTableView, column: Option<&NSTableColumn>, row: isize,
        ) -> Option<Retained<NSView>> {
            (|| {
                let row = self.ivars().rows.get(usize::try_from(row).ok()?)?;
                let column = column?.identifier().to_string();
                Some(self.cell(table, row, &column))
            })()
        }
    }

    impl Controller {
        #[unsafe(method(tableView:heightOfRow:))]
        fn height(&self, _: &NSTableView, row: isize) -> f64 {
            self.ivars().rows.get(row as usize).map_or(32.0, |row| match row {
                Row::Command { keys, .. } => (((keys.len() + 1).div_ceil(3)) as f64) * 34.0 + 8.0,
                _ => 34.0,
            })
        }
    }
);

fn defaults(command: &Value) -> Vec<String> {
    command["default"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map_or_else(Vec::new, |s| vec![s.to_owned()])
}

fn rows(model: &Value, state: &Settings) -> Vec<Row> {
    let map = &model["keys"][context(state.inspector)];
    let commands = model["commands"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let query = state.query.to_lowercase();
    let mut rows = Vec::new();
    for category in CATEGORIES {
        let start = rows.len();
        for command in commands
            .iter()
            .filter(|c| c["category"].as_str() == Some(category))
        {
            let Some(name) = command["name"].as_str() else {
                continue;
            };
            let keys: Vec<_> = map[name]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            if !query.is_empty()
                && !name.to_lowercase().contains(&query)
                && !category.to_lowercase().contains(&query)
                && !keys.iter().any(|key| key.to_lowercase().contains(&query))
            {
                continue;
            }
            if rows.len() == start {
                rows.push(Row::Category(category.to_owned()));
            }
            rows.push(Row::Command {
                name: name.to_owned(),
                keys,
                default: defaults(command),
            });
        }
    }
    if rows.is_empty() {
        rows.push(Row::Empty);
    }
    rows
}

fn action_button(caption: &str, action: &Value) -> Object {
    let button = make(class!(NSButton), rect(0.0, 0.0, 90.0, 28.0));
    title(&button, caption);
    let _: () = message![&*button, setBezelStyle: 1_isize];
    let _: () = message![&*button, setIdentifier: &*ns(&action.to_string())];
    target(&button, sel!(performShortcut:));
    button
}

impl Controller {
    fn new(rows: Vec<Row>) -> Retained<Self> {
        let this = Self::alloc(super::mtm()).set_ivars(ControllerIvars { rows });
        // SAFETY: NSObject initializes the allocated subclass.
        unsafe { msg_send![super(this), init] }
    }

    fn cell(&self, table: &NSTableView, row: &Row, column: &str) -> Retained<NSView> {
        let id = ns(column);
        // SAFETY: The table and its delegate are alive during this callback.
        let reused: Option<Retained<NSView>> =
            unsafe { msg_send![table, makeViewWithIdentifier: &*id, owner: self] };
        let cell = reused.unwrap_or_else(|| {
            let cell = NSTableCellView::initWithFrame(
                NSTableCellView::alloc(super::mtm()),
                rect(0.0, 0.0, 180.0, 34.0),
            );
            let _: () = message![&*cell, setIdentifier: &*id];
            cell.into_super()
        });
        let children: Retained<objc2_foundation::NSArray<NSView>> = message![&*cell, subviews];
        for child in children.to_vec() {
            let _: () = message![&*child, removeFromSuperview];
        }
        let bounds = cell.bounds();
        let width = bounds.size.width;
        match (column, row) {
            ("command", Row::Category(category)) => {
                let text = label(
                    &cell,
                    rect(8.0, 5.0, (width - 16.0).max(80.0), 22.0),
                    category,
                    false,
                );
                font(&text, 13.0, 0.3);
            }
            ("command", Row::Command { name, .. }) => {
                let height = cell.frame().size.height;
                let text = label(
                    &cell,
                    rect(
                        8.0,
                        (height - 27.0).max(4.0),
                        (width - 16.0).max(80.0),
                        22.0,
                    ),
                    name,
                    false,
                );
                accessible(&text, name);
            }
            ("command", Row::Empty) => {
                label(
                    &cell,
                    rect(8.0, 5.0, 180.0, 22.0),
                    "No matching commands",
                    true,
                );
            }
            ("bindings", Row::Category(category)) => {
                let button = action_button(
                    "Reset Category…",
                    &json!({"action":"category", "name":category}),
                );
                let _: () = message![&*button, setBordered: false];
                frame(&button, rect(4.0, 2.0, 140.0, 28.0));
                add(&cell, &button);
            }
            (
                "bindings",
                Row::Command {
                    name,
                    keys,
                    default,
                },
            ) => {
                let mut lines = Vec::new();
                let mut line = Vec::new();
                for (i, key) in keys
                    .iter()
                    .map(|k| Some(k.as_str()))
                    .chain(std::iter::once(None))
                    .enumerate()
                {
                    let button = action_button(
                        key.unwrap_or("+"),
                        &json!({"action":"record", "name":name, "previous":key}),
                    );
                    accessible(
                        &button,
                        &format!("{name} {}", key.unwrap_or("Add shortcut")),
                    );
                    line.push((button, 94.0, 28.0));
                    if i % 3 == 2 || i == keys.len() {
                        lines.push((
                            layout::stack(&line, false, 6.0),
                            line.len() as f64 * 100.0 - 6.0,
                            28.0,
                        ));
                        line.clear();
                    }
                }
                let reset = action_button("↺", &json!({"action":"reset", "name":name}));
                let _: () = message![&*reset, setToolTip: &*ns(&format!("Reset {name}"))];
                let _: () = message![&*reset, setEnabled: keys != default];
                // Keep reset beside the first line, independent of the number of bindings.
                let first = lines.remove(0);
                let first = layout::stack(&[first, (reset, 34.0, 28.0)], false, 6.0);
                lines.insert(0, (first, 344.0, 28.0));
                let height = lines.len() as f64 * 34.0 - 6.0;
                let stack = layout::stack(&lines, true, 6.0);
                frame(
                    &stack,
                    rect(
                        4.0,
                        (cell.frame().size.height - height - 4.0).max(0.0),
                        344.0,
                        height,
                    ),
                );
                add(&cell, &stack);
            }
            _ => {}
        }
        cell
    }
}

pub(super) fn table(
    model: &Value,
    state: &Settings,
) -> (Retained<NSTableView>, Retained<Controller>) {
    let controller = Controller::new(rows(model, state));
    let table = NSTableView::initWithFrame(
        NSTableView::alloc(super::mtm()),
        rect(0.0, 0.0, 600.0, 400.0),
    );
    table.setRowHeight(34.0);
    table.setIntercellSpacing(objc2_foundation::NSSize::new(0.0, 0.0));
    table.setAllowsEmptySelection(true);
    table.setAllowsMultipleSelection(false);
    table.setColumnAutoresizingStyle(
        NSTableViewColumnAutoresizingStyle::UniformColumnAutoresizingStyle,
    );
    // SAFETY: The controller is retained by Settings for the table's lifetime.
    unsafe {
        table.setDataSource(Some(ProtocolObject::from_ref(&*controller)));
        table.setDelegate(Some(ProtocolObject::from_ref(&*controller)));
    }
    for (id, name, width) in [
        ("command", "Command", 206.0),
        ("bindings", "Shortcuts", 394.0),
    ] {
        let column = NSTableColumn::initWithIdentifier(NSTableColumn::alloc(super::mtm()), &ns(id));
        column.setTitle(&ns(name));
        column.setWidth(width);
        column.setResizingMask(NSTableColumnResizingOptions::AutoresizingMask);
        table.addTableColumn(&column);
    }
    (table, controller)
}

pub(super) fn perform(sender: &NSObject) {
    let identifier: Option<Retained<NSString>> = message![sender, identifier];
    let Some(action) =
        identifier.and_then(|id| serde_json::from_str::<Value>(&id.to_string()).ok())
    else {
        return;
    };
    let Some(name) = action["name"].as_str() else {
        return;
    };
    match action["action"].as_str() {
        Some("record") => start_recording(
            sender,
            name.to_owned(),
            action["previous"].as_str().map(str::to_owned),
        ),
        Some("reset") => {
            let model = snapshot();
            let command = model["commands"]
                .as_array()
                .and_then(|commands| commands.iter().find(|c| c["name"] == name));
            if let Some(command) = command {
                assign(json!({name: defaults(command)}), false);
            }
        }
        Some("category") => {
            let model = snapshot();
            let mut values = serde_json::Map::new();
            for command in model["commands"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|c| c["category"] == name)
            {
                if let Some(name) = command["name"].as_str() {
                    values.insert(name.to_owned(), json!(defaults(command)));
                }
            }
            assign(Value::Object(values), true);
        }
        _ => {}
    }
}
