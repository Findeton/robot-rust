// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! An opt-in test against a loopback Playwright run-server.

use robot_rust::browser::Browser;

#[test]
#[ignore = "requires a Playwright run-server"]
fn a_click_updates_the_page() {
    let endpoint = std::env::var("PLAYWRIGHT_WS").expect("set PLAYWRIGHT_WS");
    let browser = Browser::connect(
        &endpoint,
        &[("x-playwright-launch-options", r#"{"headless":true}"#)],
    )
    .unwrap();
    let context = browser.new_context(Default::default()).unwrap();
    let page = context.new_page().unwrap();
    page.set_default_timeout(5_000.0);
    page.set_content(r#"<input><button onclick="document.querySelector('output').textContent = document.querySelector('input').value">Save</button><output></output>"#).unwrap();
    page.locator("input").fill("ready").unwrap();
    page.locator("button").click().unwrap();
    assert_eq!(page.locator("output").inner_text().unwrap(), "ready");
    context.close().unwrap();
    browser.close();
}
