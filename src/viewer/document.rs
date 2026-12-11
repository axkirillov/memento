use super::*;

fn hit(layout: &TextLayout, point: Point<Pixels>, body: &str) -> (usize, bool) {
    let (at, inside) = match layout.index_for_position(point) {
        Ok(i) => (i, true),
        Err(i) => (i, false),
    };
    (body.floor_char_boundary(at.min(body.len())), inside)
}

fn link_at(links: &[links::Link], (at, inside): (usize, bool)) -> Option<&str> {
    if !inside {
        return None;
    }
    links
        .iter()
        .find(|link| link.span.contains(&at))
        .map(|link| link.target.as_str())
}

impl Viewer {
    pub(super) fn document_text(&self, entry: &Entry, cx: &Context<Self>) -> impl IntoElement {
        let links = entry.links();
        let link_style = HighlightStyle {
            color: Some(rgb(FOCUS).into()),
            underline: Some(UnderlineStyle {
                thickness: px(1.),
                ..Default::default()
            }),
            ..Default::default()
        };
        let selection_style = HighlightStyle {
            background_color: Some(rgb(0xb9d6ff).into()),
            ..Default::default()
        };
        let text = StyledText::new(SharedString::new(entry.body.clone())).with_highlights(
            combine_highlights(
                links.iter().map(|link| (link.span.clone(), link_style)),
                [(self.selection.range(), selection_style)],
            ),
        );
        let layout = text.layout().clone();
        let down = layout.clone();
        let moving = layout.clone();
        let up = layout.clone();
        let body = entry.body.clone();
        let down_body = body.clone();
        let move_body = body.clone();
        let up_body = body.clone();
        let hover_links = links.clone();
        let menu_links = links.clone();
        let menu_layout = layout.clone();
        let menu_body = body.clone();
        div()
            .id("document-text")
            .key_context("Document")
            .track_focus(&self.document_focus)
            .cursor(if self.over_link {
                CursorStyle::PointingHand
            } else {
                CursorStyle::IBeam
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.document_focus.focus(window);
                    let (at, _) = hit(&down, event.position, &down_body);
                    this.selection
                        .begin(&down_body, at, event.click_count, event.modifiers.shift);
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if let Some(target) =
                        link_at(&menu_links, hit(&menu_layout, event.position, &menu_body))
                    {
                        this.show_link_menu(target, event.position, window, cx);
                    }
                }),
            )
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                let (at, inside) = hit(&moving, event.position, &move_body);
                let link = !event.dragging() && link_at(&hover_links, (at, inside)).is_some();
                let changed = event.dragging() && this.selection.drag(at);
                if changed || this.over_link != link {
                    this.over_link = link;
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseUpEvent, _, cx| {
                    let (at, inside) = hit(&up, event.position, &up_body);
                    if this.selection.release(at)
                        && let Some(target) = link_at(&links, (at, inside))
                    {
                        this.follow(target, cx);
                    }
                    cx.notify();
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseUpEvent, _, cx| {
                    if this.selection.is_dragging() {
                        this.selection
                            .release(hit(&layout, event.position, &body).0);
                        cx.notify();
                    }
                }),
            )
            .child(text)
    }
}

#[cfg(test)]
mod tests {
    use super::link_at;
    use crate::links;

    #[test]
    fn context_target_is_the_link_under_the_pointer() {
        let text = "[one](./a.md) [two](https://example.org)";
        let links = links::in_text(text);
        let at = text.find("two").unwrap();
        assert_eq!(link_at(&links, (0, true)), Some("./a.md"));
        assert_eq!(link_at(&links, (at, true)), Some("https://example.org"));
        assert_eq!(link_at(&links, (at, false)), None);
        assert_eq!(link_at(&links, (text.find(' ').unwrap(), true)), None);
    }
}
