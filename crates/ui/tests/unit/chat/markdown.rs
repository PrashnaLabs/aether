use super::*;

#[test]
fn links_resolve_only_when_settled_with_backticks_and_cwd() {
    assert!(wants_link(false, true, false, "see `a.rs`", true));
    assert!(!wants_link(true, true, false, "see `a.rs`", true));
    assert!(!wants_link(false, false, false, "see `a.rs`", true));
    assert!(!wants_link(false, true, true, "see `a.rs`", true));
    assert!(!wants_link(false, true, false, "plain", true));
    assert!(!wants_link(false, true, false, "see `a.rs`", false));
}

#[test]
fn code_blocks_are_uncapped_unless_the_container_requests_a_limit() {
    let normal = Markdown::new("normal", "```rust\nlet x = 1;\n```".into());
    let style = code_block_style("monospace".into(), normal.code_block_max_height);
    assert!(style.max_size.height.is_none());
    assert!(style.overflow.y.is_none());
    let thinking = normal.code_block_max_height(px(340.));
    let style = code_block_style("monospace".into(), thinking.code_block_max_height);
    assert_eq!(style.max_size.height, Some(px(340.).into()));
    assert_eq!(style.overflow.y, Some(Overflow::Scroll));
}

#[test]
fn oversized_messages_are_clipped_for_view() {
    let short = "hello\nworld";
    assert_eq!(clip_for_view(short), short);
    let big = "line of text\n".repeat(30_000);
    let clipped = clip_for_view(&big);
    assert!(clipped.len() < 256 * 1024 + 100);
    assert!(clipped.ends_with("KB more)*"));
    assert!(clipped.contains("line of text\n\n*… message truncated in view"));
    let wide = "é".repeat(200_000);
    assert!(clip_for_view(&wide).starts_with('é'));
}

struct Page {
    source: SharedString,
    reply: bool,
}

impl gpui_kit::Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut gpui_kit::Context<Self>) -> impl IntoElement {
        let key = format!("page-{}-{}", self.reply, self.source);
        div().w(crate::theme::CONTENT_WIDTH).child(
            div()
                .debug_selector(|| "page".into())
                .child(Markdown::new(key, self.source.clone()).reply(self.reply)),
        )
    }
}

fn height(source: &str, reply: bool, cx: &mut gpui::TestAppContext) -> f32 {
    let source = SharedString::from(source.to_string());
    let (_, cx) = cx.add_window_view(|_, _| Page { source, reply });
    cx.run_until_parked();
    f32::from(cx.debug_bounds("page").expect("page is drawn").size.height)
}

#[gpui::test]
fn replies_wrap_text_early_and_leave_code_and_tables_wide(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_kit::init);
    let wide = "x".repeat(40) + " " + &"y".repeat(30);
    for text in [wide.clone(), format!("- {wide}"), format!("> {wide}")] {
        let (plain, reply) = (height(&text, false, cx), height(&text, true, cx));
        assert!(reply > plain * 1.5, "{text}: {reply} must be two lines, {plain} is one");
    }
    let table = format!("| {} | b |\n|---|---|\n| c | d |", "x ".repeat(30));
    for block in [format!("```\n{wide}\n```"), table] {
        let (plain, reply) = (height(&block, false, cx), height(&block, true, cx));
        assert!(reply <= plain, "{block}: {reply} must not wrap more than {plain}");
    }
}

#[test]
fn softened_reply_text_never_drops_below_readable_contrast() {
    use crate::schemes::preview_palette;
    for appearance in aether_core::Appearance::ALL {
        let palette = preview_palette(appearance);
        let color = |hex| gpui_kit::Hsla::from(gpui_kit::rgb(hex));
        let (fg, bg) = (color(palette.fg), color(palette.bg));
        let ink = bg.blend(reply_ink(fg, bg));
        assert!(contrast(ink, bg) >= 4.5, "{appearance:?}");
    }
}
