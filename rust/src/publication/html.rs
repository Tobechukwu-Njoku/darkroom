use maud::{DOCTYPE, Html, html};

use super::Report;

// Only the bundled stylesheet bypasses escaping. The renderer has no access
// to the site model, individual file reports or settings diagnostics.
pub(super) fn document(report: &Report, status: u8, conclusion: &str) -> Html {
    html! {
        (DOCTYPE)
        html lang="en" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1";
                meta http-equiv="Content-Security-Policy"
                    content="default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'";
                title { "Portfolio health · Darkroom" }
                style { (Html::from_already_escaped_const(include_str!("../../assets/publication.css"))) }
            }
            body {
                main {
                    header {
                        p.brand { "Darkroom" span { "Private offline report" } }
                        h1 { "Portfolio health" }
                        p.result data-exit=(status) {
                            strong { "Exit " (status) }
                            span { (conclusion) }
                        }
                    }
                    @if !report.summary.is_empty() {
                        section {
                            h2 { "Check summary" }
                            div {
                                @for line in &report.summary {
                                    p { (line) }
                                }
                            }
                        }
                    }
                    @for (heading, actions) in report.actions() {
                        section {
                            h2 { (heading) }
                            ul {
                                @for action in actions {
                                    li { (action) }
                                }
                            }
                        }
                    }
                    @if let Some(note) = report.follow_up() {
                        footer { (note) }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_text_is_always_escaped() {
        let message = "</style><script>alert(1)</script> &";
        let report = Report {
            summary: vec![message.into()],
            problems: vec![message.into()],
            ..Report::default()
        };
        let html = document(&report, 1, message).into_string();
        assert!(!html.contains("<script"));
        assert_eq!(
            html.matches("&lt;script&gt;alert(1)&lt;/script&gt; &amp;")
                .count(),
            3
        );
    }
}
