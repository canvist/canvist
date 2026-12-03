//! The navigation and embedding policy shared by browser-facing document
//! serializers and the extensions that insert links and videos.

/// Whether a link target may be emitted as an HTML `href`.
///
/// Allows HTTP, HTTPS, and mailto schemes (case-insensitively), plus
/// relative references, including fragments and protocol-relative URLs.
/// Callers must still HTML-escape the attribute value. This policy is for
/// links, not resource URLs such as image sources or iframe targets.
#[must_use]
pub fn is_safe_link_url(href: &str) -> bool {
	let lower = href.trim_start().to_ascii_lowercase();
	let path_start = lower.find(['/', '?', '#']).unwrap_or(lower.len());
	// A colon after the path starts is part of the reference, not a scheme.
	let has_scheme = lower.find(':').is_some_and(|end| end < path_start);

	!has_scheme
		|| ["http:", "https:", "mailto:"]
			.iter()
			.any(|scheme| lower.starts_with(scheme))
}

/// The video block that may embed `src` in an `<iframe>`: `youtube` for an
/// `http(s)://` or `//` URL on YouTube's hosts, `twitch` for one on
/// Twitch's, and `None` for anything else, such as another site or a
/// `javascript:` URL, which must never reach an `<iframe>`. TipTap's video
/// commands refuse such URLs too. Browsers treat a backslash as a path
/// separator in `http`, `https`, and protocol-relative URLs, so the authority
/// ends at `\` as well as `/`, `?`, and `#`.
///
/// ```
/// use canvist_model::video_kind;
///
/// assert_eq!(video_kind("https://youtu.be/dQw4w9WgXcQ"), Some("youtube"));
/// assert_eq!(video_kind("//www.twitch.tv/videos/1"), Some("twitch"));
/// assert_eq!(video_kind("https://notyoutube.com/watch"), None);
/// assert_eq!(video_kind("javascript:alert(1)//youtube.com"), None);
/// ```
#[must_use]
pub fn video_kind(src: &str) -> Option<&'static str> {
	let lower = src.trim().to_ascii_lowercase();

	if lower
		.chars()
		.any(|ch| ch.is_ascii_control() || ch.is_whitespace())
	{
		return None;
	}

	let rest = ["https://", "http://", "//"]
		.into_iter()
		.find_map(|scheme| lower.strip_prefix(scheme))?;
	let authority = rest.split(['/', '\\', '?', '#']).next().unwrap_or_default();
	let host = authority.rsplit('@').next().unwrap_or_default();
	let host = host.split(':').next().unwrap_or_default();

	if !host
		.bytes()
		.all(|byte| byte.is_ascii_alphanumeric() || byte == b'.' || byte == b'-')
	{
		return None;
	}

	let on = |domain: &str| {
		host.strip_suffix(domain)
			.is_some_and(|subdomain| subdomain.is_empty() || subdomain.ends_with('.'))
	};

	if ["youtube.com", "youtube-nocookie.com", "youtu.be"]
		.into_iter()
		.any(on)
	{
		Some("youtube")
	} else if on("twitch.tv") {
		Some("twitch")
	} else {
		None
	}
}

#[cfg(test)]
mod tests {
	use super::video_kind;

	#[test]
	fn video_kind_ends_authority_at_backslash_per_url_standard() {
		let cases = [
			// Backslash before the dot (authority ends before `.youtube.com` / `.twitch.tv`).
			"https://host.example\\.youtube.com/watch?v=1",
			"http://host.example\\.youtube.com/watch?v=1",
			"//host.example\\.youtube.com/watch?v=1",
			"https://host.example\\.youtube-nocookie.com/embed/1",
			"https://host.example\\.youtu.be/1",
			"https://host.example\\.twitch.tv/videos/1",
			"http://host.example\\.twitch.tv/videos/1",
			"//host.example\\.twitch.tv/videos/1",
			// Backslash instead of dot/slash.
			"https://host.example\\youtube.com/watch?v=1",
			"http://host.example\\youtube.com/watch?v=1",
			"//host.example\\youtube.com/watch?v=1",
			"https://host.example\\twitch.tv/videos/1",
			"http://host.example\\twitch.tv/videos/1",
			"//host.example\\twitch.tv/videos/1",
		];

		for url in cases {
			assert_eq!(video_kind(url), None, "expected None for {url:?}");
		}
	}

	#[test]
	fn video_kind_rejects_control_whitespace_and_non_hostname_chars_per_url_standard() {
		let cases = [
			"https://host.example\t.youtube.com/watch?v=1",
			"https://host.example\n.youtube.com/watch?v=1",
			"https://host.example\r.twitch.tv/videos/1",
			"https://www.youtube.com/watch\t?v=1",
			"https://www.youtube.com/watch\n?v=1",
			"https://host%2eexample.youtube.com/watch?v=1",
			"https://host%2eexample.twitch.tv/videos/1",
		];

		for url in cases {
			assert_eq!(video_kind(url), None, "expected None for {url:?}");
		}
	}

	#[test]
	fn video_kind_accepts_allowlisted_hosts() {
		let cases = [
			("https://youtube.com/watch?v=1", Some("youtube")),
			("https://www.youtube.com/watch?v=1", Some("youtube")),
			("http://m.youtube.com/watch?v=1", Some("youtube")),
			("//www.youtube.com/embed/1", Some("youtube")),
			("https://youtu.be/dQw4w9WgXcQ", Some("youtube")),
			("https://youtube-nocookie.com/embed/1", Some("youtube")),
			("https://www.youtube-nocookie.com/embed/1", Some("youtube")),
			("https://www.youtube.com:443/watch?v=1", Some("youtube")),
			("HTTPS://WWW.YOUTUBE.COM/watch?v=1", Some("youtube")),
			("  https://www.youtube.com/watch?v=1  ", Some("youtube")),
			("https://twitch.tv/videos/1", Some("twitch")),
			("http://www.twitch.tv/videos/1", Some("twitch")),
			("//player.twitch.tv/?channel=demo", Some("twitch")),
			("https://www.twitch.tv:443/videos/1", Some("twitch")),
			("HTTP://WWW.TWITCH.TV/videos/1", Some("twitch")),
			("\n\t https://www.twitch.tv/videos/1 \t\n", Some("twitch")),
		];

		for (url, expected) in cases {
			assert_eq!(video_kind(url), expected, "unexpected result for {url:?}");
		}
	}
}
