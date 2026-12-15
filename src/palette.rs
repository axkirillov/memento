use gpui::{prelude::*, *};
use gpui_component::input::{Escape, Input, InputEvent, InputState, MoveDown, MoveUp};

actions!(palette, [SelectNext, SelectPrevious]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-n", SelectNext, Some("Palette")),
        KeyBinding::new("ctrl-p", SelectPrevious, Some("Palette")),
    ]);
}

pub enum PaletteEvent {
    Chosen(usize),
    Entered(String),
    Dismissed,
}

impl EventEmitter<PaletteEvent> for Palette {}

pub struct Item {
    pub title: String,
    pub hint: String,
}

pub struct Palette {
    items: Vec<Item>,
    matching: Vec<usize>,
    selected: usize,
    asks_for_text: bool,
    query: Entity<InputState>,
    _subscription: Subscription,
}

impl Palette {
    pub fn new(items: Vec<Item>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::build(items, "Run a command", false, window, cx)
    }

    pub fn asking(placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::build(vec![], placeholder, true, window, cx)
    }

    fn build(
        items: Vec<Item>,
        placeholder: &'static str,
        asks_for_text: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let subscription = cx.subscribe(&query, |this, query, event, cx| match event {
            InputEvent::Change => this.filter(cx),
            InputEvent::PressEnter { .. } if this.asks_for_text => {
                let text = query.read(cx).value().trim().to_owned();
                if !text.is_empty() {
                    cx.emit(PaletteEvent::Entered(text));
                }
            }
            InputEvent::PressEnter { .. } => {
                if let Some(item) = this.matching.get(this.selected) {
                    cx.emit(PaletteEvent::Chosen(*item));
                }
            }
            _ => {}
        });
        query.update(cx, |input, cx| input.focus(window, cx));
        Self {
            matching: (0..items.len()).collect(),
            items,
            selected: 0,
            asks_for_text,
            query,
            _subscription: subscription,
        }
    }

    fn filter(&mut self, cx: &mut Context<Self>) {
        let query = self.query.read(cx).value().to_lowercase();
        self.matching = (0..self.items.len())
            .filter(|index| {
                let title = self.items[*index].title.to_lowercase();
                query.split_whitespace().all(|word| title.contains(word))
            })
            .collect();
        self.selected = 0;
        cx.notify();
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        if !self.matching.is_empty() {
            self.selected = self
                .selected
                .saturating_add_signed(delta)
                .min(self.matching.len() - 1);
            cx.notify();
        }
    }
}

impl Render for Palette {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.matching.iter().enumerate().map(|(row, index)| {
            let item = &self.items[*index];
            let index = *index;
            div()
                .id(("command", index))
                .flex()
                .justify_between()
                .gap_4()
                .px_3()
                .py_2()
                .rounded_sm()
                .cursor_pointer()
                .when(row == self.selected, |d| d.bg(rgb(0xd6e4fa)))
                .when(row != self.selected, |d| d.hover(|d| d.bg(rgb(0xe4eaf3))))
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(PaletteEvent::Chosen(index))))
                .child(item.title.clone())
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(0x53657a))
                        .child(item.hint.clone()),
                )
        });
        let panel = div()
            .w(px(520.))
            .max_h(px(420.))
            .mt(px(90.))
            .p_2()
            .flex()
            .flex_col()
            .gap_2()
            .bg(rgb(0xfafbfd))
            .border_1()
            .border_color(rgb(0xc5cfdc))
            .rounded_lg()
            .shadow_lg()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(Input::new(&self.query))
            .child(
                div()
                    .id("commands")
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(rows)
                    .when(self.matching.is_empty() && !self.asks_for_text, |d| {
                        d.child(div().px_3().py_2().child("No matching command"))
                    }),
            );
        deferred(
            div()
                .absolute()
                .inset_0()
                .flex()
                .justify_center()
                .items_start()
                .occlude()
                .key_context("Palette")
                .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.step(1, cx)))
                .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| this.step(-1, cx)))
                .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                    this.step(1, cx);
                    cx.stop_propagation();
                }))
                .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                    this.step(-1, cx);
                    cx.stop_propagation();
                }))
                .on_action(cx.listener(|_, _: &Escape, _, cx| cx.emit(PaletteEvent::Dismissed)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_, _, _, cx| cx.emit(PaletteEvent::Dismissed)),
                )
                .child(panel),
        )
        .with_priority(2)
    }
}
