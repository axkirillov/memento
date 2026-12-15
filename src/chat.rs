use crate::plugins::{AgentChoice, Role};
use gpui::{prelude::*, *};
use gpui_component::input::{Input, InputEvent, InputState};

const QUIET: u32 = 0x53657a;
const FOCUS: u32 = 0x285592;

pub enum ChatEvent {
    Send(String),
    Agent(String),
    Stop,
    Close,
}

impl EventEmitter<ChatEvent> for Chat {}

pub struct Chat {
    title: String,
    agents: Vec<AgentChoice>,
    agent: String,
    messages: Vec<(Role, SharedString)>,
    busy: bool,
    input: Entity<InputState>,
    scroll: ScrollHandle,
    _subscription: Subscription,
}

impl Chat {
    pub fn new(
        title: String,
        agents: Vec<AgentChoice>,
        agent: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Add a note, or press Enter to finish the edits")
        });
        let subscription = cx.subscribe_in(&input, window, |this, input, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) && !this.busy {
                let text = input.read(cx).value().to_string();
                input.update(cx, |input, cx| input.set_value("", window, cx));
                cx.emit(ChatEvent::Send(text));
            }
        });
        Self {
            title,
            agents,
            agent,
            messages: vec![],
            busy: false,
            input,
            scroll: ScrollHandle::new(),
            _subscription: subscription,
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.input.update(cx, |input, cx| input.focus(window, cx));
    }

    pub fn push(&mut self, role: Role, text: String, cx: &mut Context<Self>) {
        self.messages.push((role, text.into()));
        self.scroll.scroll_to_bottom();
        cx.notify();
    }

    pub fn set_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.busy = busy;
        cx.notify();
    }

    fn picker(&self, cx: &Context<Self>) -> Div {
        let mut picker = div().flex().gap_1();
        for (index, choice) in self.agents.iter().enumerate() {
            let chosen = choice.id == self.agent;
            let id = choice.id.clone();
            picker = picker.child(
                div()
                    .id(("agent", index))
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .text_sm()
                    .cursor_pointer()
                    .when(chosen, |d| d.bg(rgb(FOCUS)).text_color(rgb(0xffffff)))
                    .when(!chosen, |d| d.hover(|d| d.bg(rgb(0xd6e4fa))))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.agent != id && !this.busy {
                            this.agent = id.clone();
                            cx.emit(ChatEvent::Agent(id.clone()));
                            cx.notify();
                        }
                    }))
                    .child(choice.title.clone()),
            );
        }
        picker
    }

    fn message(index: usize, role: Role, text: &SharedString) -> Stateful<Div> {
        let (label, background) = match role {
            Role::User => ("You", 0xe4ecf9),
            Role::Assistant => ("Agent", 0xffffff),
            Role::Tool => ("Buffer", 0xedf1f8),
            Role::Error => ("Problem", 0xfbe9e7),
        };
        div()
            .id(("message", index))
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .rounded_md()
            .bg(rgb(background))
            .child(div().text_xs().text_color(rgb(QUIET)).child(label))
            .child(
                div()
                    .text_sm()
                    .when(role == Role::Tool || role == Role::User, |d| {
                        d.font_family("Menlo").text_xs()
                    })
                    .child(text.clone()),
            )
    }
}

impl Render for Chat {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let messages = self
            .messages
            .iter()
            .enumerate()
            .map(|(index, (role, text))| Self::message(index, *role, text));
        div()
            .key_context("Chat")
            .w(px(380.))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(0xf3f6fb))
            .border_l_1()
            .border_color(rgb(0xd8dfe8))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(self.title.clone()),
                    )
                    .child(
                        div()
                            .id("close-chat")
                            .flex_none()
                            .text_sm()
                            .cursor_pointer()
                            .text_color(rgb(FOCUS))
                            .hover(|d| d.underline())
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(ChatEvent::Close)))
                            .child("Close"),
                    ),
            )
            .child(div().px_3().pb_2().child(self.picker(cx)))
            .child(
                div()
                    .id("messages")
                    .track_scroll(&self.scroll)
                    .overflow_y_scroll()
                    .min_h_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .px_3()
                    .children(messages),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .when(self.busy, |d| {
                        d.child(
                            div()
                                .flex()
                                .justify_between()
                                .text_sm()
                                .text_color(rgb(QUIET))
                                .child("The agent is working…")
                                .child(
                                    div()
                                        .id("stop")
                                        .cursor_pointer()
                                        .text_color(rgb(FOCUS))
                                        .hover(|d| d.underline())
                                        .on_click(
                                            cx.listener(|_, _, _, cx| cx.emit(ChatEvent::Stop)),
                                        )
                                        .child("Stop"),
                                ),
                        )
                    })
                    .child(Input::new(&self.input)),
            )
    }
}
