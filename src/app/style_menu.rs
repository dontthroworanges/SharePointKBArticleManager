//! The paragraph styles in the page's right-click menu. The menu stays the browser's own (it has
//! the spelling suggestions and the clipboard), with a Styles submenu added to it.
//!
//! Only the page knows what the cursor is in once the click has moved it, so the menu waits
//! while the page is asked, and opens when `answer` is given its reply.

use super::{ParagraphKind, QUOTE_STYLE, STYLES};
use crate::webview::*;
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use windows_core::{EventRevoker, Interface, Result};

/// A menu waiting for the page's reply to question `id`.
struct Waiting {
    id: u64,
    args: CoreWebView2ContextMenuRequestedEventArgs,
    deferral: Deferral,
}

pub struct StyleMenu {
    submenu: CoreWebView2ContextMenuItem,
    separator: CoreWebView2ContextMenuItem,
    styles: Vec<(ParagraphKind, CoreWebView2ContextMenuItem)>,
    /// The style in use where the menu was last opened.
    current: Rc<Cell<Option<ParagraphKind>>>,
    waiting: Rc<RefCell<Option<Waiting>>>,
    _events: Vec<EventRevoker>,
}

impl StyleMenu {
    /// Adds the styles to the page's menu; `on_style` is told of a choice.
    pub fn new(
        core: &CoreWebView2,
        on_style: impl Fn(ParagraphKind) + Clone + 'static,
    ) -> Result<Self> {
        let environment: ICoreWebView2Environment9 =
            core.cast::<ICoreWebView2_2>()?.Environment()?.cast()?;
        let create = |label: &str, kind| {
            environment.CreateContextMenuItem(label, None::<&IRandomAccessStream>, kind)
        };
        // Made once and used in every menu, as WebView2 recommends.
        let submenu = create("Styles", CoreWebView2ContextMenuItemKind::Submenu)?;
        let separator = create("", CoreWebView2ContextMenuItemKind::Separator)?;
        let children = submenu.Children()?;
        let mut styles = Vec::new();
        let mut events = Vec::new();
        let current = Rc::new(Cell::new(None));
        for (name, kind) in STYLES.into_iter().chain([QUOTE_STYLE]) {
            let item = create(name, CoreWebView2ContextMenuItemKind::Radio)?;
            let on_style = on_style.clone();
            let current = Rc::clone(&current);
            events.push(item.CustomItemSelected(move |_, _| {
                // Choosing Quote again would take the quote away.
                if current.get() != Some(kind) {
                    on_style(kind);
                }
            })?);
            children.Append(&item)?;
            styles.push((kind, item));
        }

        let waiting = Rc::new(RefCell::new(None::<Waiting>));
        let last_id = Cell::new(0);
        events.push(core.cast::<ICoreWebView2_11>()?.ContextMenuRequested({
            let waiting = Rc::clone(&waiting);
            move |core, args| {
                let (Some(core), Some(args)) = (core.as_ref(), args.as_ref()) else {
                    return;
                };
                // A menu still waiting (the page was busy) opens without the styles.
                let earlier = waiting.borrow_mut().take();
                if let Some(earlier) = earlier {
                    _ = earlier.deferral.Complete();
                }
                if !args
                    .ContextMenuTarget()
                    .and_then(|target| target.IsEditable())
                    .unwrap_or(false)
                {
                    return;
                }
                let Ok(deferral) = args.GetDeferral() else {
                    return;
                };
                let id = last_id.get() + 1;
                last_id.set(id);
                *waiting.borrow_mut() = Some(Waiting {
                    id,
                    args: args.clone(),
                    deferral,
                });
                let question = json!({ "type": "menu", "id": id }).to_string();
                if let Err(error) = core.PostWebMessageAsJson(&question) {
                    crate::log::log!("asking the page about its menu failed: {error:?}");
                    let failed = waiting.borrow_mut().take();
                    if let Some(failed) = failed {
                        _ = failed.deferral.Complete();
                    }
                }
            }
        })?);
        Ok(Self {
            submenu,
            separator,
            styles,
            current,
            waiting,
            _events: events,
        })
    }

    /// Opens the waiting menu, now that the page has said whether styles can be used there
    /// (`styles`) and which one is (`kind`, none if they differ).
    pub fn answer(&self, message: &Value) {
        let waiting = {
            let mut waiting = self.waiting.borrow_mut();
            if waiting.as_ref().map(|menu| menu.id) != message["id"].as_u64() {
                return;
            }
            waiting.take()
        };
        let Some(menu) = waiting else { return };
        if message["styles"].as_bool() == Some(true)
            && let Err(error) = self.add(&menu.args, shown_kind(message))
        {
            crate::log::log!("adding styles to the page's menu failed: {error:?}");
        }
        if let Err(error) = menu.deferral.Complete() {
            crate::log::log!("opening the page's menu failed: {error:?}");
        }
    }

    fn add(
        &self,
        args: &CoreWebView2ContextMenuRequestedEventArgs,
        current: Option<ParagraphKind>,
    ) -> Result<()> {
        self.current.set(current);
        for (kind, item) in &self.styles {
            item.SetIsChecked(current == Some(*kind))?;
        }
        let items = args.MenuItems()?;
        let mut names = Vec::new();
        for index in 0..items.Size()? {
            let item = items.GetAt(index)?;
            names.push((
                item.Name()?,
                item.Kind()? == CoreWebView2ContextMenuItemKind::Separator,
            ));
        }
        crate::log::log!("page menu: {names:?}, style {current:?}");
        let at = styles_place(&names) as u32;
        items.InsertAt(at, &self.submenu)?;
        items.InsertAt(at + 1, &self.separator)
    }
}

/// Where the styles go among the menu's items (each one's name, and whether it is a separator):
/// first, but below the spelling suggestions and their separator.
fn styles_place(items: &[(String, bool)]) -> usize {
    if !items.first().is_some_and(|(name, _)| name == "spellCheck") {
        return 0;
    }
    items
        .iter()
        .position(|(_, separator)| *separator)
        .map_or(0, |separator| separator + 1)
}

fn shown_kind(message: &Value) -> Option<ParagraphKind> {
    match message["kind"].as_str()? {
        "normal" => Some(ParagraphKind::Normal),
        "quote" => Some(ParagraphKind::Quote),
        "heading" => Some(ParagraphKind::Heading(
            message["level"].as_u64()?.clamp(1, 6) as u8,
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(names: &[&str]) -> Vec<(String, bool)> {
        names
            .iter()
            .map(|name| (name.to_string(), *name == "separator"))
            .collect()
    }

    #[test]
    fn styles_come_first_but_below_the_spelling_suggestions() {
        assert_eq!(styles_place(&items(&["undo", "separator", "cut"])), 0);
        let misspelled = ["spellCheck", "spellCheck", "addToDictionary", "separator", "cut"];
        assert_eq!(styles_place(&items(&misspelled)), 4);
        assert_eq!(styles_place(&items(&["spellCheck"])), 0);
        assert_eq!(styles_place(&[]), 0);
    }

    #[test]
    fn the_style_shown_is_the_one_the_page_gives() {
        assert_eq!(
            shown_kind(&json!({ "kind": "heading", "level": 3 })),
            Some(ParagraphKind::Heading(3))
        );
        assert_eq!(
            shown_kind(&json!({ "kind": "quote" })),
            Some(ParagraphKind::Quote)
        );
        assert_eq!(shown_kind(&json!({ "kind": null })), None);
    }
}
