pub struct SignInPage {
    pub headers: Vec<(&'static str, String)>,
    pub html: String,
}

pub fn sign_in_page(succeeded: bool, nonce: &str, provider: Option<&str>) -> SignInPage {
    let title = if succeeded {
        "Signed in"
    } else {
        "Sign-in failed"
    };
    let heading = if succeeded {
        format!("{} is connected", provider.unwrap_or("Your model"))
    } else {
        "Sign-in didn’t finish".to_string()
    };
    let advice = if succeeded {
        "You can close this tab and return to Nod."
    } else {
        "Return to Nod and try connecting again."
    };
    let button = if succeeded {
        r#"<button type="button" id="close">Close page</button>"#
    } else {
        ""
    };
    let close = if succeeded {
        "document.getElementById('close').addEventListener('click', () => window.close()); window.close();"
    } else {
        ""
    };
    SignInPage {
        headers: vec![
            ("Content-Type", "text/html; charset=utf-8".to_string()),
            ("Cache-Control", "no-store".to_string()),
            ("Referrer-Policy", "no-referrer".to_string()),
            (
                "Content-Security-Policy",
                format!(
                    "default-src 'none'; script-src 'nonce-{nonce}'; style-src 'nonce-{nonce}'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
                ),
            ),
        ],
        html: format!(
            r##"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>{title} · Nod</title>
  <style nonce="{nonce}">
    :root {{ color-scheme: light dark; --background: #fdfcfe; --foreground: #211c28; --muted: #6d6273; }}
    * {{ box-sizing: border-box; }}
    body {{ margin: 0; min-height: 100svh; display: grid; place-items: center; padding: 32px 24px; background: var(--background); color: var(--foreground); font-family: Inter, system-ui, -apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif; -webkit-font-smoothing: antialiased; }}
    main {{ width: min(100%, 400px); text-align: center; }}
    .brand {{ display: flex; align-items: center; justify-content: center; gap: 10px; margin-bottom: 40px; font-size: 26px; font-weight: 650; letter-spacing: -1px; }}
    .brand svg {{ width: 36px; height: 36px; }}
    h1 {{ margin: 0 0 12px; font-size: 28px; font-weight: 600; letter-spacing: -.8px; line-height: 1.2; }}
    p {{ margin: 0; color: var(--muted); font-size: 15px; line-height: 1.7; }}
    button {{ margin-top: 24px; border: 0; border-radius: 999px; padding: 12px 20px; background: #ff91ac; color: #191919; font: inherit; cursor: pointer; }}
    button:hover {{ background: #ffd0d9; }}
    button:focus-visible {{ outline: 2px solid currentColor; outline-offset: 4px; }}
    @media (prefers-color-scheme: dark) {{ :root {{ --background: #1e1b21; --foreground: #f5f1f6; --muted: #ada4b6; }} }}
  </style>
</head>
<body>
  <main aria-labelledby="title">
    <div class="brand"><svg viewBox="0 0 32 32" fill="none" aria-hidden="true"><circle cx="16" cy="16" r="10" stroke="currentColor" stroke-width="4"/><circle cx="25" cy="6" r="4" fill="#ff91ac"/></svg><span>Nod</span></div>
    <h1 id="title">{heading}</h1>
    <p>{advice}</p>
    {button}
  </main>
  <script nonce="{nonce}">
    try {{ history.replaceState(null, '', location.pathname); }} catch {{}}
    {close}
  </script>
</body>
</html>"##
        ),
    }
}
