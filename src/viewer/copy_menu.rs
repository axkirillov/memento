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

fn move_to_trash(path: &Path) -> Result<(), String> {
    use objc2_foundation::{NSFileManager, NSURL};
    let kind = path
        .symlink_metadata()
        .map_err(|e| e.to_string())?
        .file_type();
    if !(kind.is_file() || kind.is_symlink()) {
        return Err("not a file or symbolic link".into());
    }
    let url = NSURL::from_file_path(path).ok_or("invalid file path")?;
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&url, None)
        .map_err(|e| e.to_string())
}

impl Viewer {
    pub(super) fn show_source_menu(
        &mut self,
        sources: &[String],
        can_trash: bool,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut items = match sources {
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
        if can_trash {
            items.push(PopupMenuItem::separator());
            for source in sources {
                let Ok(path) = std::path::absolute(source) else {
                    continue;
                };
                let label = if sources.len() == 1 {
                    "Move to Trash…".to_owned()
                } else {
                    format!("Move to Trash… {}", self.short_path(source))
                };
                let viewer = cx.weak_entity();
                items.push(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                    let _ = viewer.update(cx, |this, cx| this.confirm_trash(&path, window, cx));
                }));
            }
        }
        self.show_copy_menu(items, position, window, cx);
    }

    fn confirm_trash(&self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let answer = window.prompt(
            PromptLevel::Warning,
            "Move this file to the Trash?",
            path.to_str(),
            &["Cancel", "Move to Trash"],
            cx,
        );
        let path = path.to_owned();
        cx.spawn(async move |this, cx| {
            if answer.await != Ok(1) {
                return;
            }
            let result = cx
                .background_executor()
                .spawn(async move {
                    move_to_trash(&path)
                        .map_err(|error| format!("Could not trash {}: {error}", path.display()))
                })
                .await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(()) => this.reload(cx),
                Err(error) => {
                    this.link_status = Some(error);
                    cx.notify();
                }
            });
        })
        .detach();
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

#[cfg(test)]
mod tests {
    use super::move_to_trash;

    #[test]
    fn refuses_a_source_replaced_by_a_directory() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("SKILL.md");
        std::fs::create_dir(&path).unwrap();
        assert!(move_to_trash(&path).is_err());
        assert!(path.is_dir());
    }
}
