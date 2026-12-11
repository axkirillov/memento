use super::*;
use gpui_component::menu::{PopupMenu, PopupMenuItem};

pub(super) struct CopyMenu {
    menu: Entity<PopupMenu>,
    position: Point<Pixels>,
    _dismiss: Subscription,
}

impl CopyMenu {
    pub(super) fn overlay(&self) -> impl IntoElement {
        deferred(
            div().absolute().inset_0().occlude().child(
                anchored()
                    .position(self.position)
                    .snap_to_window_with_margin(px(8.))
                    .child(self.menu.clone()),
            ),
        )
        .with_priority(1)
    }
}

fn copy_item(label: impl Into<SharedString>, text: String) -> PopupMenuItem {
    PopupMenuItem::new(label).on_click(move |_, _, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
    })
}

fn file_item(label: impl Into<SharedString>, path: &Path) -> PopupMenuItem {
    match std::path::absolute(path) {
        Ok(path) => copy_item(label, path.display().to_string()),
        Err(error) => PopupMenuItem::label(format!("Path unavailable: {error}")),
    }
}

impl Viewer {
    pub(super) fn show_source_menu(
        &mut self,
        sources: &[String],
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = match sources {
            [] => return,
            [source] => vec![file_item("Copy file path", Path::new(source))],
            sources => std::iter::once(PopupMenuItem::label("Copy file path"))
                .chain(
                    sources
                        .iter()
                        .map(|s| file_item(self.short_path(s), Path::new(s))),
                )
                .collect(),
        };
        self.show_copy_menu(items, position, window, cx);
    }

    pub(super) fn show_link_menu(
        &mut self,
        target: &str,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let item = match self.resolve_link(target) {
            Ok(Target::File(path)) => file_item("Copy file path", &path),
            _ => copy_item("Copy link address", target.to_owned()),
        };
        self.show_copy_menu(vec![item], position, window, cx);
    }

    fn show_copy_menu(
        &mut self,
        items: Vec<PopupMenuItem>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = window.focused(cx);
        let menu = PopupMenu::build(window, cx, |menu, _, _| {
            items.into_iter().fold(
                menu.scrollable(true)
                    .when_some(focus, |menu, focus| menu.action_context(focus)),
                PopupMenu::item,
            )
        });
        let dismiss = cx.subscribe(&menu, |this, _, _: &DismissEvent, cx| {
            this.copy_menu = None;
            cx.notify();
        });
        menu.focus_handle(cx).focus(window);
        self.copy_menu = Some(CopyMenu {
            menu,
            position,
            _dismiss: dismiss,
        });
        cx.stop_propagation();
        cx.notify();
    }
}
