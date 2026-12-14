//! Server-side rendering through `canvist_layout`.

use std::sync::Arc;

#[cfg(feature = "ssr")]
use canvist_layout::DisplayList;
#[cfg(feature = "ssr")]
use canvist_layout::DisplayOptions;
#[cfg(feature = "ssr")]
use canvist_layout::DocumentLayout;
use canvist_layout::HtmlDocument;
use canvist_layout::HtmlOptions;
#[cfg(feature = "ssr")]
use canvist_layout::LayoutOptions;
#[cfg(feature = "ssr")]
use canvist_layout::ParleyMeasurer;
use canvist_layout::Theme;

use crate::Doc;
#[cfg(feature = "ssr")]
use crate::HeadlessError;

/// Atkinson Hyperlegible, under the SIL Open Font License (see
/// `fonts/AtkinsonHyperlegible-OFL.txt`).
#[cfg(all(feature = "ssr", not(feature = "scene")))]
static BUNDLED_FONT: &[u8] = include_bytes!("../fonts/AtkinsonHyperlegible-Regular.ttf");

#[cfg(feature = "ssr")]
fn bundled_font() -> &'static [u8] {
	#[cfg(feature = "scene")]
	{
		canvist_paint::bundled_font()
	}
	#[cfg(not(feature = "scene"))]
	{
		BUNDLED_FONT
	}
}

/// Renders documents to HTML and SVG the way the canvas editor lays them
/// out, so a page can show a document before the editor loads and swap in
/// the canvas without the text moving.
///
/// SVG needs real text measurements, so the renderer shapes text with
/// `parley` and its own fonts, never the system's: the bundled Atkinson
/// Hyperlegible stands in for every generic family until
/// `Renderer::register_font` adds the app's fonts. Measurements are cached
/// per renderer, so keep one per thread and reuse it.
///
/// ```
/// use canvist_headless::Engine;
/// use canvist_headless::Format;
/// use canvist_headless::Renderer;
///
/// let doc = Engine::starter_kit().parse(Format::Markdown, "# Hello")?;
/// let renderer = Renderer::new();
///
/// assert!(renderer.html(&doc, 600.0).html.contains("Hello"));
/// # Ok::<(), canvist_headless::HeadlessError>(())
/// ```
#[derive(Debug)]
pub struct Renderer {
	theme: Arc<Theme>,
	#[cfg(feature = "ssr")]
	measurer: Option<ParleyMeasurer>,
}

impl Default for Renderer {
	fn default() -> Self {
		Self::new()
	}
}

impl Renderer {
	/// A renderer with the StarterKit theme and the bundled font.
	#[must_use]
	pub fn new() -> Self {
		Self::with_theme(Arc::new(Theme::starter_kit()))
	}

	/// A renderer with `theme` and the bundled font.
	#[must_use]
	pub fn with_theme(theme: Arc<Theme>) -> Self {
		Self {
			theme,
			#[cfg(feature = "ssr")]
			measurer: None,
		}
	}

	#[cfg(feature = "ssr")]
	fn measurer(&mut self) -> &mut ParleyMeasurer {
		self.measurer.get_or_insert_with(|| {
			let mut measurer = ParleyMeasurer::new();
			measurer.register_static_font(bundled_font());
			measurer
		})
	}

	/// Register a TrueType or OpenType font and return the family names it
	/// added, for themes that name them.
	#[cfg(feature = "ssr")]
	pub fn register_font(&mut self, data: Vec<u8>) -> Vec<String> {
		self.measurer().register_font(data)
	}

	/// Semantic HTML and its stylesheet, `width` pixels wide. The CSS pins
	/// line breaking so the HTML wraps where the canvas does.
	#[must_use]
	pub fn html(&self, doc: &Doc, width: f32) -> HtmlDocument {
		canvist_layout::to_html(doc.document(), &self.theme, &HtmlOptions::new(width))
	}

	/// The whole document as an SVG image `width` pixels wide.
	#[cfg(feature = "ssr")]
	pub fn svg(&mut self, doc: &Doc, width: f32) -> Result<String, HeadlessError> {
		Ok(canvist_layout::to_svg(&self.display_list(doc, width)?))
	}

	/// The whole document laid out `width` pixels wide, as the display list
	/// [`Renderer::svg`] paints. Native hosts paint it with their own
	/// painter to check that their layout matches server rendering.
	#[cfg(feature = "ssr")]
	pub fn display_list(&mut self, doc: &Doc, width: f32) -> Result<DisplayList, HeadlessError> {
		let document = doc.document();
		let mut layout =
			DocumentLayout::new(document, self.theme.clone(), LayoutOptions::new(width));
		layout.layout_all(document, self.measurer())?;

		Ok(layout.display_list(&DisplayOptions::viewport(0.0, layout.height())))
	}
}
