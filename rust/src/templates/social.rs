use maud::{Html, html};

pub(super) fn link(kind: &str, url: &str) -> Html {
    // Most outlines are carried over from the original About page.
    let (label, shape) = match kind {
        "instagram" => (
            "Instagram",
            html! {
                rect x="3" y="3" width="18" height="18" rx="5" {}
                circle cx="12" cy="12" r="4" {}
                circle cx="17.5" cy="6.5" r=".9" fill="currentColor" stroke="none" {}
            },
        ),
        "x" => (
            "X",
            html! {
                path d="M4 4l6.8 9.1L4.4 20M20 4l-6.4 6.9M8.2 4H4l11.8 16H20z" {}
            },
        ),
        "facebook" => (
            "Facebook",
            html! {
                path d="M14 21v-7.5h2.6l.4-3H14V8.6c0-.9.3-1.6 1.6-1.6H17V4.3a20 20 0 0 0-2.2-.1c-2.2 0-3.8 1.4-3.8 3.9v2.4H8.5v3H11V21z" {}
            },
        ),
        "linkedin" => (
            "LinkedIn",
            html! {
                rect x="3" y="3" width="18" height="18" rx="3" {}
                path d="M8 10.5V17M8 7.2v.1M12 17v-3.6c0-1.6 1-2.6 2.3-2.6s2 .9 2 2.6V17M12 10.5V17" {}
            },
        ),
        "behance" => (
            "Behance",
            html! {
                path d="M3 7h5a2.5 2.5 0 0 1 0 5H3zM3 12h5.5a2.5 2.5 0 0 1 0 5H3zM14.5 13.5H21a3.3 3.3 0 1 0-1 2.6M15.5 7.5h4" {}
            },
        ),
        "flickr" => (
            "Flickr",
            html! {
                circle cx="7" cy="12" r="3.5" {}
                circle cx="17" cy="12" r="3.5" {}
            },
        ),
        "youtube" => (
            "YouTube",
            html! {
                rect x="2.5" y="5.5" width="19" height="13" rx="4" {}
                path d="M10 9.2v5.6l4.8-2.8z" {}
            },
        ),
        "500px" => (
            "500px",
            html! {
                path d="M7 4H3v4h2a2 2 0 1 1-2 2M9.5 6a2 2 0 0 1 4 0v4a2 2 0 0 1-4 0zM16 6a2 2 0 0 1 4 0v4a2 2 0 0 1-4 0zM8 21v-6h2a2 2 0 1 1 0 4H8M14 15l4 5m0-5-4 5" {}
            },
        ),
        "linktree" => (
            "Linktree",
            html! {
                path d="M12 21v-5M12 3v7m-6-5 6 5 6-5M4 10h16m-14 5 6-5 6 5" {}
            },
        ),
        "email" => (
            "Email",
            html! {
                rect x="3" y="5" width="18" height="14" rx="3" {}
                path d="M4 7l8 6 8-6" {}
            },
        ),
        _ => return html! { a href=(url) { (kind) } },
    };
    html! {
        a href=(url) aria-label=(label) {
            svg aria-hidden="true" focusable="false" viewBox="0 0 24 24" fill="none"
                stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" {
                (shape)
            }
        }
    }
}
