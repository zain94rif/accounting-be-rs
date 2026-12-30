use topcoat::{
    Result,
    context::Cx,
    view::{View, component, view},
};

#[component]
pub(crate) async fn page_heading(
    cx: &Cx,
    eyebrow: &str,
    title: &str,
    description: &str,
) -> Result<impl View> {
    Ok(view! {
        <div class="page-heading">
            <div>
                <p class="eyebrow">(eyebrow)</p>
                <h1>(title)</h1>
                <p class="subheading">(description)</p>
            </div>
        </div>
    })
}

#[component]
pub(crate) async fn empty_state(cx: &Cx, title: &str, description: &str) -> Result<impl View> {
    Ok(view! {
        <div class="empty-state">
            <strong>(title)</strong>
            (description)
        </div>
    })
}
