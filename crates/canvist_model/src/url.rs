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
/// ends at `\` as well as `/`, `?`, and `#`. ASCII tabs and newlines are
/// removed first, as the URL standard does; the whitespace and control check
/// then covers the authority only, since a browser percent-encodes such
/// characters in the path, the query, and the fragment.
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
	// The URL standard removes ASCII tabs and newlines from a URL before
	// reading it; lower-case on the way through, then trim ASCII whitespace
	// only (non-ASCII whitespace such as U+00A0 is not trimmed by browsers).
	let mut cleaned = String::with_capacity(src.len());
	for ch in src.chars() {
		if !matches!(ch, '\t' | '\n' | '\r') {
			cleaned.push(ch.to_ascii_lowercase());
		}
	}
	let lower = cleaned.trim_ascii();

	let rest = ["https://", "http://", "//"]
		.into_iter()
		.find_map(|scheme| lower.strip_prefix(scheme))?;
	let authority = rest.split(['/', '\\', '?', '#']).next().unwrap_or_default();

	// A browser refuses a URL whose authority holds whitespace or a control
	// character; in the path, the query, and the fragment it
	// percent-encodes them and carries on, so they are ignored there.
	if authority
		.chars()
		.any(|ch| ch.is_ascii_control() || ch.is_whitespace())
	{
		return None;
	}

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
			"https://host%2eexample.youtube.com/watch?v=1",
			"https://host%2eexample.twitch.tv/videos/1",
		];

		for url in cases {
			assert_eq!(video_kind(url), None, "expected None for {url:?}");
		}
	}

	#[test]
	fn video_kind_removes_tabs_and_newlines_like_a_browser() {
		// The URL standard removes ASCII tabs and newlines from a URL
		// before reading it, so each URL with one inside must classify
		// exactly like the same URL without it.
		let pairs = [
			// Host position.
			(
				"https://host.example\t.youtube.com/watch?v=1",
				"https://host.example.youtube.com/watch?v=1",
			),
			(
				"https://host.example\n.youtube.com/watch?v=1",
				"https://host.example.youtube.com/watch?v=1",
			),
			(
				"https://host.example\r.twitch.tv/videos/1",
				"https://host.example.twitch.tv/videos/1",
			),
			// Path position.
			(
				"https://www.youtube.com/watch\t?v=1",
				"https://www.youtube.com/watch?v=1",
			),
			(
				"https://www.youtube.com/watch\n?v=1",
				"https://www.youtube.com/watch?v=1",
			),
			// Query position.
			(
				"https://www.youtube.com/watch?v=1\t&list=PLx",
				"https://www.youtube.com/watch?v=1&list=PLx",
			),
			(
				"https://www.youtube.com/watch?v=1\n&list=PLx",
				"https://www.youtube.com/watch?v=1&list=PLx",
			),
			(
				"https://www.twitch.tv/videos/1?\ta=b",
				"https://www.twitch.tv/videos/1?a=b",
			),
			// A tab or newline inside the host lands back on a provider
			// host once removed, as in a browser.
			(
				"https://www.you\ttube.com/watch?v=1",
				"https://www.youtube.com/watch?v=1",
			),
			(
				"https://www.youtube.com\n/watch?v=1",
				"https://www.youtube.com/watch?v=1",
			),
		];

		for (dirty, clean) in pairs {
			assert_eq!(
				video_kind(dirty),
				video_kind(clean),
				"expected {dirty:?} to classify like {clean:?}"
			);
		}

		// Hosts written with percent-encoding stay refused.
		assert_eq!(
			video_kind("https://host%2eexample.youtube.com/watch?v=1"),
			None
		);
		assert_eq!(
			video_kind("https://host%2eexample.twitch.tv/videos/1"),
			None
		);
	}

	#[test]
	fn video_kind_refuses_whitespace_and_controls_in_the_authority_only() {
		// A browser refuses a URL whose authority holds whitespace or a
		// control character: after the scheme, in the host, and before an
		// `@`.
		let refused = [
			"\u{a0}https://www.youtube.com/watch?v=1",
			"https://www.youtube.com\u{a0}",
			"https:// www.youtube.com/watch?v=1",
			"https://\u{a0}www.youtube.com/watch?v=1",
			"https://www.yout ube.com/watch?v=1",
			"https://www.yout\u{b}ube.com/watch?v=1",
			"https://user name@www.youtube.com/watch?v=1",
			"https://user\u{0}name@www.youtube.com/watch?v=1",
		];

		for url in refused {
			assert_eq!(video_kind(url), None, "expected None for {url:?}");
		}

		// In the path, the query, and the fragment a browser
		// percent-encodes those characters, so they must classify like the
		// clean URL.
		let pairs = [
			// Path.
			(
				"https://www.youtube.com/wa\u{b}ch?v=1",
				"https://www.youtube.com/watch?v=1",
			),
			(
				"https://www.youtube.com/watch\u{a0}?v=1",
				"https://www.youtube.com/watch?v=1",
			),
			(
				"https://www.twitch.tv/videos\u{a0}/1",
				"https://www.twitch.tv/videos/1",
			),
			// Query.
			(
				"https://www.youtube.com/watch?v=1\u{b}&list=PLx",
				"https://www.youtube.com/watch?v=1&list=PLx",
			),
			(
				"https://www.youtube.com/watch?v=1\u{0}",
				"https://www.youtube.com/watch?v=1",
			),
			// Fragment.
			(
				"https://www.youtube.com/watch?v=1#\u{0}t=30s",
				"https://www.youtube.com/watch?v=1#t=30s",
			),
		];

		for (dirty, clean) in pairs {
			assert_eq!(
				video_kind(dirty),
				video_kind(clean),
				"expected {dirty:?} to classify like {clean:?}"
			);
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
