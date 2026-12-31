//! Pictures.

use std::path::Path;

use fdl_core::model::{BlockId, BlockKind};
use gpui_kit::{
    assets::IconName,
    component::{ActiveTheme as _, Icon, h_flex},
    prelude::*,
    *,
};

use super::Editor;

const MAX_HEIGHT: Pixels = px(480.);

impl Editor {
    pub(super) fn render_image(&mut self, id: BlockId, cx: &mut Context<Self>) -> AnyElement {
        let Some(BlockKind::Image { src, width, caption, .. }) = self.core.kind_of(id) else {
            return Empty.into_any_element();
        };
        let (width, caption) = (*width, caption.clone().filter(|caption| !caption.is_empty()));
        let theme = cx.theme();
        let missing = {
            let (color, background, radius) = (theme.muted_foreground, theme.muted, theme.radius);
            let name = Path::new(src).file_name().map_or(src.clone(), |name| name.to_string_lossy().into_owned());
            move || {
                h_flex()
                    .gap_2()
                    .p_3()
                    .rounded(radius)
                    .bg(background)
                    .text_sm()
                    .text_color(color)
                    .child(Icon::new(IconName::ImageOff))
                    .child(name.clone())
                    .into_any_element()
            }
        };
        let picture = img(source(src, self.source.folder()))
            .max_w_full()
            .max_h(MAX_HEIGHT)
            .when_some(width, |picture, width| picture.w(px(width)))
            .rounded(theme.radius)
            .object_fit(ObjectFit::ScaleDown)
            .with_fallback(missing);
        let caption = caption.map(|caption| div().pt_1().text_sm().text_color(theme.muted_foreground).child(caption));
        self.atomic(id, div().child(picture).children(caption), cx)
    }
}

fn source(src: &str, folder: &Path) -> ImageSource {
    if src.starts_with("https://") || src.starts_with("http://") {
        return SharedString::from(src.to_owned()).into();
    }
    folder.join(src).into()
}
