use crate::catalog::{self, Catalog, Entry, Kind, Locations};
use crate::chat::{Chat, ChatEvent};
use crate::commit;
use crate::editor::{self, Editor, EditorEvent, Status};
use crate::links::{self, Target};
use crate::palette::{self, Palette, PaletteEvent};
use crate::plugins::{self, Event, FileContext, Plugin, Request, When};
use crate::selection::Selection;
mod commands;
mod copy_menu;
mod document;
use commands::Command;
use copy_menu::CopyMenu;
use futures::{StreamExt, channel::mpsc};
use gpui::{prelude::*, *};
use gpui_component::{
    Root, Theme, ThemeMode,
    input::{Input, InputEvent, InputState},
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

actions!(
    memento,
    [
        Find,
        Refresh,
        Next,
        Previous,
        Back,
        CopyPassage,
        SelectDocument,
        OpenPalette,
        Save,
        FocusEditor,
        Close,
        Quit
    ]
);

const PAPER: u32 = 0xfafbfd;
const INDEX: u32 = 0xedf1f8;
const INK: u32 = 0x192943;
const QUIET: u32 = 0x53657a;
const SELECTION: u32 = 0xd6e4fa;
const FOCUS: u32 = 0x285592;

struct OpenedPalette {
    palette: Entity<Palette>,
    commands: Vec<Command>,
    focused_before: Option<FocusHandle>,
    _subscription: Subscription,
}

struct Viewer {
    paths: Locations,
    catalog: Arc<Catalog>,
    visible: Vec<usize>,
    selected: usize,
    kind: Option<Kind>,
    query: Entity<InputState>,
    focus: FocusHandle,
    document_focus: FocusHandle,
    selection: Selection,
    over_link: bool,
    list: UniformListScrollHandle,
    page: ScrollHandle,
    loading: bool,
    reload_pending: bool,
    show_issues: bool,
    search_task: Option<Task<()>>,
    link_task: Option<Task<()>>,
    linked_pages: Vec<(Entry, Point<Pixels>)>,
    link_status: Option<String>,
    copy_menu: Option<CopyMenu>,
    editor: Entity<Editor>,
    neovim: bool,
    editing: Option<PathBuf>,
    repository: Option<String>,
    plugins: Vec<Plugin>,
    plugin_events: plugins::Events,
    chat: Option<(usize, Entity<Chat>, Subscription)>,
    palette: Option<OpenedPalette>,
    _subscriptions: [Subscription; 3],
}

impl Viewer {
    fn new(paths: Locations, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search titles, text and paths"));
        let subscription = cx.subscribe(&query, |this, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.filter(cx);
            }
        });
        let page = ScrollHandle::new();
        let editor = cx.new(|cx| Editor::new(page.clone(), cx));
        let editor_events = cx.subscribe_in(
            &editor,
            window,
            |this, _, event: &EditorEvent, window, cx| match event {
                EditorEvent::Exited { early } => this.editor_exited(*early, cx),
                EditorEvent::Follow(target) => this.follow(target, cx),
                EditorEvent::LinkMenu(target, position) => {
                    this.show_link_menu(target, *position, window, cx)
                }
            },
        );
        let editor_changes = cx.observe(&editor, |_, _, cx| cx.notify());
        let (plugin_events, mut received) = mpsc::unbounded();
        cx.spawn_in(window, async move |this, cx| {
            while let Some((index, event)) = received.next().await {
                let delivered = this.update_in(cx, |this, window, cx| {
                    this.plugin_event(index, event, window, cx)
                });
                if delivered.is_err() {
                    return;
                }
            }
        })
        .detach();
        let viewer = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            let _ = viewer.update(cx, |this, cx| this.confirm_quit(window, cx));
            false
        });
        let mut this = Self {
            plugins: plugins::load(paths.plugin_roots()),
            paths,
            catalog: Arc::default(),
            visible: vec![],
            selected: 0,
            kind: None,
            query,
            focus: cx.focus_handle(),
            document_focus: cx.focus_handle(),
            selection: Selection::default(),
            over_link: false,
            list: UniformListScrollHandle::new(),
            page,
            loading: false,
            reload_pending: false,
            show_issues: false,
            search_task: None,
            link_task: None,
            linked_pages: Vec::new(),
            link_status: None,
            copy_menu: None,
            editor,
            neovim: Editor::available(),
            editing: None,
            repository: None,
            plugin_events,
            chat: None,
            palette: None,
            _subscriptions: [subscription, editor_events, editor_changes],
        };
        this.reload(cx);
        this.query.update(cx, |input, cx| input.focus(window, cx));
        this
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            self.reload_pending = true;
            return;
        }
        self.loading = true;
        let paths = self.paths.clone();
        let scan = cx
            .background_executor()
            .spawn(async move { catalog::load(&paths) });
        cx.spawn(async move |this, cx| {
            let catalog = scan.await;
            let _ = this.update(cx, |this, cx| {
                this.search_task = None;
                this.catalog = Arc::new(catalog);
                this.visible.clear();
                this.selected = 0;
                this.loading = false;
                this.show_issues = false;
                if std::mem::take(&mut this.reload_pending) {
                    this.reload(cx);
                } else {
                    this.filter(cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn filter(&mut self, cx: &mut Context<Self>) {
        let catalog = self.catalog.clone();
        let query = self.query.read(cx).value();
        let kind = self.kind;
        let pool = cx.background_executor().clone();
        self.search_task = Some(cx.spawn(async move |this, cx| {
            if !query.is_empty() {
                pool.timer(Duration::from_millis(80)).await;
            }
            let visible = pool
                .spawn(async move { catalog.matches(&query, kind) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let selected = this
                    .visible
                    .get(this.selected)
                    .and_then(|id| visible.iter().position(|v| v == id))
                    .unwrap_or(0);
                this.visible = visible;
                this.select(selected, true, cx);
            });
        }));
        cx.notify();
    }

    fn select(&mut self, row: usize, scroll: bool, cx: &mut Context<Self>) {
        self.selected = row;
        self.selection = Selection::default();
        self.over_link = false;
        self.link_task = None;
        self.linked_pages.clear();
        self.link_status = None;
        self.show_issues = false;
        self.page.set_offset(point(px(0.), px(0.)));
        if scroll && row < self.visible.len() {
            self.list.scroll_to_item(row, ScrollStrategy::Center);
        }
        self.sync_editor(cx);
        cx.notify();
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        if !self.visible.is_empty() {
            self.select(
                self.selected
                    .saturating_add_signed(delta)
                    .min(self.visible.len() - 1),
                true,
                cx,
            );
        }
    }

    fn filters(&self, cx: &Context<Self>) -> Div {
        let mut filters = div().flex().gap_1();
        for (kind, label) in [
            (None, "All"),
            (Some(Kind::Memory), "Memories"),
            (Some(Kind::Instruction), "Instructions"),
            (Some(Kind::Skill), "Skills"),
        ] {
            filters = filters.child(
                div()
                    .id(label)
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .text_sm()
                    .cursor_pointer()
                    .when(self.kind == kind, |d| {
                        d.bg(rgb(FOCUS)).text_color(rgb(0xffffff))
                    })
                    .when(self.kind != kind, |d| d.hover(|d| d.bg(rgb(SELECTION))))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.kind = kind;
                        this.filter(cx);
                    }))
                    .child(label),
            );
        }
        filters
    }

    fn index(&self, cx: &mut Context<Self>) -> Div {
        let count = if self.loading {
            "Reading sources…".into()
        } else {
            format!(
                "{} of {} entries",
                self.visible.len(),
                self.catalog.entries.len()
            )
        };
        let list =
            uniform_list(
                "catalog",
                self.visible.len(),
                cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                    range
                        .map(|row| {
                            let entry = &this.catalog.entries[this.visible[row]];
                            let sources = entry.sources.clone();
                            let can_trash = !entry.database_row;
                            div()
                                .id(row)
                                .h(px(58.))
                                .flex()
                                .flex_col()
                                .justify_center()
                                .gap_1()
                                .px_4()
                                .cursor_pointer()
                                .border_l_2()
                                .border_color(rgb(if row == this.selected { FOCUS } else { INDEX }))
                                .when(row == this.selected, |d| d.bg(rgb(SELECTION)))
                                .when(row != this.selected, |d| d.hover(|d| d.bg(rgb(0xe4eaf3))))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.focus.focus(window);
                                    this.select(row, false, cx);
                                }))
                                .on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                        this.show_source_menu(
                                            &sources,
                                            can_trash,
                                            event.position,
                                            window,
                                            cx,
                                        );
                                    }),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(entry.title.clone()),
                                )
                                .child(
                                    div().truncate().text_xs().text_color(rgb(QUIET)).child(
                                        format!("{} / {}", entry.kind.label(), entry.context),
                                    ),
                                )
                        })
                        .collect()
                }),
            )
            .track_scroll(self.list.clone())
            .min_h_0()
            .flex_1();
        div()
            .w(px(350.))
            .flex_none()
            .h_full()
            .bg(rgb(INDEX))
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .px_4()
                    .pt_4()
                    .pb_3()
                    .child(Input::new(&self.query))
                    .child(self.filters(cx)),
            )
            .child(list)
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .p_3()
                    .text_sm()
                    .text_color(rgb(QUIET))
                    .child(count)
                    .child(
                        div()
                            .id("refresh")
                            .cursor_pointer()
                            .text_color(rgb(FOCUS))
                            .hover(|d| d.underline())
                            .on_click(cx.listener(|this, _, _, cx| this.reload(cx)))
                            .child("Refresh"),
                    ),
            )
            .when(!self.catalog.issues.is_empty(), |d| {
                d.child(
                    div()
                        .id("issues")
                        .px_3()
                        .pb_3()
                        .text_sm()
                        .cursor_pointer()
                        .text_color(rgb(FOCUS))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.link_task = None;
                            this.link_status = None;
                            this.show_issues = !this.show_issues;
                            this.page.set_offset(point(px(0.), px(0.)));
                            this.sync_editor(cx);
                            cx.notify();
                        }))
                        .child(if self.show_issues {
                            "Back to entry".into()
                        } else {
                            format!("View source issues ({})", self.catalog.issues.len())
                        }),
                )
            })
    }

    fn short_path(&self, source: &str) -> String {
        Path::new(source)
            .strip_prefix(&self.paths.home)
            .map(|p| format!("~/{}", p.display()))
            .unwrap_or_else(|_| source.to_owned())
    }

    fn current(&self) -> Option<&Entry> {
        self.linked_pages
            .last()
            .map(|(entry, _)| entry)
            .or_else(|| {
                self.visible
                    .get(self.selected)
                    .map(|id| &self.catalog.entries[*id])
            })
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        self.link_task = None;
        self.link_status = None;
        if let Some((_, offset)) = self.linked_pages.pop() {
            self.selection = Selection::default();
            self.over_link = false;
            self.page.set_offset(offset);
        }
        self.sync_editor(cx);
        cx.notify();
    }

    fn resolve_link(&self, target: &str) -> Result<Target, &'static str> {
        let source = self
            .current()
            .filter(|entry| !entry.database_row)
            .and_then(|e| e.sources.first())
            .map(Path::new);
        links::resolve(target, source, &self.paths.home)
    }

    fn follow(&mut self, target: &str, cx: &mut Context<Self>) {
        self.link_task = None;
        self.link_status = None;
        match self.resolve_link(target) {
            Ok(Target::Web(url)) => cx.open_url(url.as_str()),
            Ok(Target::File(path)) => self.open_file(path, cx),
            Err(error) => self.link_status = Some(error.to_string()),
        }
        cx.notify();
    }

    fn open_file(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        self.link_task = None;
        let same_page = self
            .linked_pages
            .last()
            .is_some_and(|(entry, _)| entry.sources.iter().any(|source| Path::new(source) == path));
        if !same_page && self.linked_pages.len() >= 32 {
            self.link_status = Some("Go back before opening another linked file.".into());
            cx.notify();
            return;
        }
        self.link_status = Some("Opening file…".into());
        let load = cx.background_executor().spawn(async move {
            Entry::linked(&path).map_err(|e| format!("Could not open {}: {e}", path.display()))
        });
        self.link_task = Some(cx.spawn(async move |this, cx| {
            let result = load.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(entry) => {
                        this.selection = Selection::default();
                        this.over_link = false;
                        if same_page && let Some((current, _)) = this.linked_pages.last_mut() {
                            *current = entry;
                        } else {
                            this.linked_pages.push((entry, this.page.offset()));
                        }
                        this.link_status = None;
                        this.page.set_offset(point(px(0.), px(0.)));
                        this.sync_editor(cx);
                    }
                    Err(error) => this.link_status = Some(error),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn open_source(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.current().is_some_and(|entry| entry.database_row) {
            self.kind = Some(Kind::Memory);
            self.query
                .update(cx, |input, cx| input.set_value(path.to_owned(), window, cx));
            self.filter(cx);
        } else {
            self.open_file(path.into(), cx);
        }
    }

    fn source_row(&self, index: usize, source: &str, cx: &Context<Self>) -> impl IntoElement {
        let open_path = source.to_owned();
        let copy_path = source.to_owned();
        let can_trash = self
            .current()
            .is_some_and(|entry| !entry.database_row && entry.kind != Kind::LinkedFile);
        div()
            .id(("source", index))
            .text_xs()
            .text_color(rgb(FOCUS))
            .font_family("Menlo")
            .cursor_pointer()
            .underline()
            .on_click(
                cx.listener(move |this, _, window, cx| this.open_source(&open_path, window, cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.show_source_menu(
                        std::slice::from_ref(&copy_path),
                        can_trash,
                        event.position,
                        window,
                        cx,
                    );
                }),
            )
            .child(self.short_path(source))
    }

    fn copy_selection(&self, cx: &mut App) {
        if let Some(entry) = self.current()
            && let Some(text) = self.selection.excerpt(&entry.body)
        {
            cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
        }
    }

    fn reader(&self, cx: &Context<Self>) -> Div {
        let page = div()
            .id("reader-scroll")
            .track_scroll(&self.page)
            .overflow_y_scroll()
            .size_full();
        let mut text = div()
            .flex()
            .flex_col()
            .max_w(px(840.))
            .py_8()
            .px_8()
            .gap_4();
        if self.show_issues {
            text = text
                .child(div().text_2xl().child("Sources not loaded"))
                .child("Other sources remain available. Refresh to try again.")
                .children(
                    self.catalog
                        .issues
                        .iter()
                        .cloned()
                        .map(|message| div().text_sm().child(message)),
                );
        } else if let Some(entry) = self.current() {
            text = text
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(QUIET))
                        .child(if entry.database_row {
                            entry.context.clone()
                        } else {
                            self.file_label(entry, cx)
                        }),
                )
                .child(
                    div()
                        .text_2xl()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(entry.title.clone()),
                )
                .child(
                    div().flex().flex_col().gap_1().children(
                        entry
                            .sources
                            .iter()
                            .enumerate()
                            .map(|(i, source)| self.source_row(i, source, cx)),
                    ),
                )
                .child(
                    div()
                        .border_t_1()
                        .border_color(rgb(0xd8dfe8))
                        .pt_5()
                        .line_height(px(24.))
                        .child(if self.editing.is_some() {
                            self.editor.clone().into_any_element()
                        } else {
                            self.document_text(entry, cx).into_any_element()
                        }),
                );
        } else {
            let (title, hint) = if self.loading {
                (
                    "Reading your collection…",
                    "Memories, instructions and skills will appear here.",
                )
            } else if self.catalog.entries.is_empty() {
                (
                    "No entries found",
                    "Refresh after adding a memory, instruction file or skill. You can also pass a project directory when starting Memento.",
                )
            } else {
                (
                    "No matching entries",
                    "Try fewer words or choose All to search every kind of entry.",
                )
            };
            text = text.child(div().text_2xl().child(title)).child(hint);
        }
        div()
            .min_w_0()
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .when(!self.linked_pages.is_empty() && !self.show_issues, |d| {
                d.child(
                    div()
                        .id("back")
                        .px_8()
                        .py_2()
                        .cursor_pointer()
                        .text_color(rgb(FOCUS))
                        .hover(|d| d.underline())
                        .on_click(cx.listener(|this, _, _, cx| this.back(cx)))
                        .child("‹ Back"),
                )
            })
            .child(div().min_h_0().flex_1().child(page.child(text)))
            .when_some(self.link_status.clone(), |d, message| {
                d.child(div().px_4().py_2().bg(rgb(INDEX)).text_sm().child(message))
            })
            .children(self.editor_status(cx))
    }

    fn file_label(&self, entry: &Entry, cx: &Context<Self>) -> String {
        let mut label = entry.kind.label().to_owned();
        if self.editing.is_some() {
            let editor = self.editor.read(cx);
            for part in [editor.mode_label(), editor.modified().then_some("Unsaved")]
                .into_iter()
                .flatten()
            {
                label.push_str(" · ");
                label.push_str(part);
            }
        }
        label
    }
}

impl Render for Viewer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .key_context("Memento")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .bg(rgb(PAPER))
            .text_color(rgb(INK))
            .on_action(cx.listener(|this, _: &Find, window, cx| {
                this.query.update(cx, |q, cx| q.focus(window, cx))
            }))
            .on_action(cx.listener(|this, _: &Refresh, _, cx| this.reload(cx)))
            .on_action(cx.listener(|this, _: &CopyPassage, _, cx| this.copy_selection(cx)))
            .on_action(cx.listener(|this, _: &SelectDocument, _, cx| {
                if let Some(entry) = this.current() {
                    this.selection.all(entry.body.len());
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &Back, _, cx| this.back(cx)))
            .on_action(cx.listener(|this, _: &Next, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &Previous, _, cx| this.step(-1, cx)))
            .on_action(
                cx.listener(|this, _: &OpenPalette, window, cx| this.toggle_palette(window, cx)),
            )
            .on_action(cx.listener(|this, _: &Save, _, cx| this.editor.read(cx).save()))
            .on_action(cx.listener(|this, _: &FocusEditor, window, cx| {
                if this.editing.is_some() {
                    this.editor.read(cx).focus.focus(window);
                }
            }))
            .on_action(cx.listener(|this, _: &Quit, window, cx| this.confirm_quit(window, cx)))
            .on_action(cx.listener(|this, _: &Close, window, cx| this.confirm_quit(window, cx)))
            .child(self.index(cx))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if this.editing.is_some()
                    && this.focus.is_focused(window)
                    && this
                        .editor
                        .update(cx, |editor, cx| editor.key_down(event, cx))
                {
                    cx.stop_propagation();
                }
            }))
            .child(self.reader(cx))
            .when_some(self.chat.as_ref(), |d, (_, chat, _)| d.child(chat.clone()))
            .when_some(self.copy_menu.as_ref(), |d, menu| d.child(menu.overlay()))
            .when_some(self.palette.as_ref(), |d, opened| {
                d.child(opened.palette.clone())
            })
    }
}

pub fn run() {
    let locations = Locations::local();
    Application::new().run(move |cx: &mut App| {
        gpui_component::init(cx);
        editor::init(cx);
        Theme::change(ThemeMode::Light, None, cx);
        palette::bind_keys(cx);
        cx.bind_keys([
            KeyBinding::new("cmd-c", CopyPassage, Some("Document")),
            KeyBinding::new("cmd-a", SelectDocument, Some("Document")),
            KeyBinding::new("cmd-f", Find, Some("Memento")),
            KeyBinding::new("cmd-r", Refresh, Some("Memento")),
            KeyBinding::new("cmd-left", Back, Some("Memento && !Input && !Editor")),
            KeyBinding::new("cmd-k", OpenPalette, Some("Memento")),
            KeyBinding::new("cmd-s", Save, Some("Memento")),
            KeyBinding::new("enter", FocusEditor, Some("Memento && !Input && !Editor")),
            KeyBinding::new("cmd-]", Next, Some("Memento")),
            KeyBinding::new("cmd-[", Previous, Some("Memento")),
            KeyBinding::new("down", Next, Some("Memento && !Input && !Editor")),
            KeyBinding::new("up", Previous, Some("Memento && !Input && !Editor")),
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("cmd-w", Close, None),
        ]);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_action(|_: &Close, cx| cx.quit());
        cx.set_menus(vec![
            Menu {
                name: "Memento".into(),
                items: vec![MenuItem::action("Quit Memento", Quit)],
            },
            Menu {
                name: "Collection".into(),
                items: vec![
                    MenuItem::action("Command palette", OpenPalette),
                    MenuItem::action("Save", Save),
                    MenuItem::action("Find", Find),
                    MenuItem::action("Refresh", Refresh),
                    MenuItem::action("Back from linked file", Back),
                    MenuItem::action("Previous entry", Previous),
                    MenuItem::action("Next entry", Next),
                ],
            },
        ]);
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(1080.), px(730.)), cx);
        cx.open_window(
            WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("Memento".into()),
                    ..Default::default()
                }),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(720.), px(420.))),
                ..Default::default()
            },
            |window, cx| {
                let view = cx.new(|cx| Viewer::new(locations, window, cx));
                cx.new(|cx| Root::new(view, window, cx))
            },
        )
        .expect("Memento could not open its window");
        cx.activate(true);
    });
}
