//! The assistant's provider in the window (`docs/12` M3-T4): the status
//! line's persistent "Certificate not verified" chip while the provider that
//! answers is one whose certificate is not checked (`docs/03` §4.5). The chip
//! opens Settings > AI Providers. The assistant popover (M3-T5) shows the same
//! warning beside the provider in its picker.

use std::rc::Rc;

use gpui::{Context, IntoElement, Window};
use nsn_backend::AiProviderInfo;

use super::ShellView;
use crate::ai_source::AiSource;
use crate::skin::ChromeAction;
use crate::widgets::{Button, ButtonVariant, IconName};

/// What the window knows of the providers.
pub(super) struct AiState {
    source: Rc<dyn AiSource>,
    /// The name of the provider that answers, when its certificate is not
    /// being verified.
    unverified: Option<&'static str>,
}

/// The provider a request goes to: the default if it is set up, else the
/// first one that is enabled and set up.
fn answering(providers: &[AiProviderInfo]) -> Option<&AiProviderInfo> {
    providers
        .iter()
        .find(|info| info.is_default && info.enabled && info.configured())
        .or_else(|| {
            providers
                .iter()
                .find(|info| info.enabled && info.configured())
        })
}

impl ShellView {
    /// Give the window the provider settings a backend serves: the AI menu
    /// entry and the status chip. Call it once, right after
    /// [`ShellView::new`], only when the backend serves them.
    pub fn set_ai_source(
        &mut self,
        source: Rc<dyn AiSource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ai = Some(AiState {
            source,
            unverified: None,
        });
        self.refresh_actions(window, cx);
        self.reload_ai(window, cx);
    }

    /// A provider was saved, removed or made the default: read them again.
    pub fn ai_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reload_ai(window, cx);
    }

    /// The name of the answering provider when its certificate is not being
    /// verified, for the chip and for tests.
    #[must_use]
    pub const fn ai_unverified(&self) -> Option<&'static str> {
        match &self.ai {
            Some(state) => state.unverified,
            None => None,
        }
    }

    fn reload_ai(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(state) = &self.ai else {
            return;
        };
        let reply = state.source.providers();
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(providers)) = reply.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if let Some(state) = this.ai.as_mut() {
                    state.unverified = answering(&providers)
                        .filter(|info| info.unverified())
                        .map(|info| info.kind.label());
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The status line's chip while the answering provider is unverified.
    pub(super) fn status_ai_chip(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let name = self.ai_unverified()?;
        Some(
            Button::labelled(
                "status-ai-unverified",
                "Certificate not verified",
                format!("Certificate not verified for {name}. Open AI settings"),
                self.theme,
            )
            .leading_icon(IconName::Warning)
            .variant(ButtonVariant::Danger)
            .height(gpui::px(f32::from(
                self.theme.size.button.saturating_sub(8),
            )))
            .on_click(cx.listener(|this, _event, window, cx| {
                this.perform(ChromeAction::AiSettings, window, cx);
            }))
            .into_any_element(),
        )
    }
}
