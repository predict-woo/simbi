//! Opens a file, or a sample note, in the editor. Nothing is saved.
//!
//! `GPUI_KIT_DRIVER=stdin cargo run -p simbi-editor --example editor --features driver`
//! takes commands such as `type hello` and `screenshot /tmp/editor.png`.

use std::path::PathBuf;

use gpui_kit::{assets::AllAssets, component::ActiveTheme as _, *};
use simbi_editor::{Editor, EditorEvent, EditorOptions};

const SAMPLE: &str = r#"# Weekly sync

Launch slips to **Friday**; QA needs the *extra* days [[12:34]]. See the [plan](https://example.com/plan) and run `make release` once `main` is ~~red~~ green.

## Action items

- Sam owns the rollback plan [[1:02:33]]
    - Draft by Wednesday
    - Review with the team
- Update the status page

1. Freeze the branch
2. Tag the release
3. Write the notes

- [x] Book the room
- [ ] Send the summary to everyone who could not make it to the meeting this week

> The best plan is the one we actually follow.

> [!tip] Remember
> Backups run at midnight.

| Owner | Task | Due |
| --- | --- | ---: |
| Sam | Rollback plan | Wed |
| Kim | Status page | Thu |

```rust
fn main() {
    // Say hello
    println!("Hello, {}", "world");
}
```

---

Energy is $E = mc^2$, 회의 내용을 정리합니다.
"#;

fn main() {
    let path = std::env::args_os().nth(1).map(PathBuf::from);
    let text = match &path {
        Some(path) => std::fs::read_to_string(path).expect("a readable Markdown file"),
        None => SAMPLE.to_owned(),
    };
    let folder = path.and_then(|path| path.parent().map(PathBuf::from)).unwrap_or_default();
    gpui_kit::application().with_assets(AllAssets).run(move |cx| {
        gpui_kit::init(cx);
        simbi_editor::init(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
            let options = EditorOptions {
                folder,
                is_known_target: |target| target.contains(':'),
                has_variables: true,
                ..EditorOptions::default()
            };
            let editor = cx.new(|cx| Editor::new(&text, options, window, cx));
            editor.update(cx, |editor, cx| editor.set_spell_check(true, cx));
            window.focus(&editor.focus_handle(cx), cx);
            cx.subscribe(&editor, |editor, event, cx| match event {
                EditorEvent::Changed => eprintln!("{}\n", editor.update(cx, |editor, _| editor.markdown().to_owned())),
                EditorEvent::TargetClicked(target) => eprintln!("clicked {target}"),
            })
            .detach();
            cx.new(|_| Page { editor })
        })
        .detach();
        cx.activate(true);
    });
}

struct Page {
    editor: Entity<Editor>,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().bg(cx.theme().background).child(self.editor.clone())
    }
}
