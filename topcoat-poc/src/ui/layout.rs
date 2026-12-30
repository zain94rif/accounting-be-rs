use crate::ui::{auth::logout, shared::*};
use sqlx::PgPool;
use topcoat::{
    Result,
    context::{Cx, context},
    router::{Slot, href, layout},
    view::{View, view},
};

#[layout("/")]
pub(crate) async fn root_layout(cx: &Cx, slot: Slot<'_>) -> Result<impl View> {
    let user = current_user(cx).await?;
    let company_name = if let Some(user) = &user {
        sqlx::query_scalar::<_, String>("SELECT name FROM companies WHERE id = $1")
            .bind(user.company_id)
            .fetch_optional(context::<PgPool>(cx))
            .await?
            .unwrap_or_else(|| "Company workspace".to_string())
    } else {
        "Company workspace".to_string()
    };
    const STYLES: &str = r#"
        :root {
            color-scheme: light;
            --ink: #17233b;
            --muted: #718096;
            --line: #e7ebf1;
            --canvas: #f5f7fb;
            --white: #ffffff;
            --navy: #172b4d;
            --blue: #3867d6;
            --blue-soft: #edf3ff;
            --green: #17856a;
            --green-soft: #e8f7f1;
            --amber: #a56a13;
            --amber-soft: #fff5df;
            font-family: Inter, ui-sans-serif, system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif;
        }
        * { box-sizing: border-box; }
        body { margin: 0; background: var(--canvas); color: var(--ink); }
        a { color: inherit; text-decoration: none; }
        .app-shell { display: flex; min-height: 100vh; }
        .sidebar {
            width: 248px; flex: 0 0 248px; padding: 28px 18px;
            background: var(--navy); color: #d7e1f1; display: flex; flex-direction: column;
        }
        .brand { display: flex; align-items: center; gap: 12px; padding: 0 10px 34px; color: white; }
        .brand-mark {
            width: 38px; height: 38px; border-radius: 12px; display: grid; place-items: center;
            background: #527ce0; color: white; font-size: 13px; font-weight: 800; letter-spacing: .04em;
        }
        .brand-name { font-size: 15px; font-weight: 750; letter-spacing: -.02em; }
        .brand-caption { display: block; margin-top: 3px; color: #9fb0c9; font-size: 11px; font-weight: 450; }
        .nav-caption { padding: 0 11px; margin: 0 0 10px; color: #8093b0; font-size: 10px; font-weight: 750; letter-spacing: .13em; }
        .side-nav { display: grid; gap: 6px; }
        .nav-link {
            display: flex; align-items: center; gap: 12px; padding: 11px 12px; border-radius: 9px;
            color: #bfcbdd; font-size: 13px; font-weight: 550; transition: background .15s, color .15s;
        }
        .nav-link:hover, .nav-link.active { background: #293f63; color: white; }
        .nav-icon {
            display: grid; place-items: center; width: 25px; height: 25px; border-radius: 7px;
            background: #ffffff12; color: #dce7f7; font-size: 9px; font-weight: 800; letter-spacing: .02em;
        }
        .sidebar-foot { margin-top: auto; padding: 16px 10px 0; color: #91a2bc; font-size: 11px; line-height: 1.6; }
        .main-panel { min-width: 0; flex: 1; }
        .topbar {
            height: 76px; padding: 0 42px; display: flex; align-items: center; justify-content: space-between;
            background: var(--white); border-bottom: 1px solid var(--line);
        }
        .topbar-label { color: var(--muted); font-size: 12px; }
        .topbar-title { margin-top: 3px; color: var(--ink); font-size: 14px; font-weight: 700; }
        .topbar-right { display: flex; align-items: center; gap: 16px; }
        .online { display: flex; align-items: center; gap: 7px; color: var(--muted); font-size: 12px; }
        .online-dot { width: 7px; height: 7px; border-radius: 50%; background: #29a77c; }
        .avatar {
            width: 34px; height: 34px; border-radius: 50%; display: grid; place-items: center;
            background: #e9eef8; color: var(--navy); font-size: 11px; font-weight: 750;
        }
        .content { width: min(1180px, 100%); margin: 0 auto; padding: 38px 42px 56px; }
        .page-heading { display: flex; justify-content: space-between; align-items: flex-end; gap: 18px; margin-bottom: 26px; }
        .eyebrow { margin: 0 0 8px; color: var(--blue); font-size: 10px; font-weight: 800; letter-spacing: .14em; text-transform: uppercase; }
        h1 { margin: 0; color: var(--ink); font-size: clamp(24px, 3vw, 30px); line-height: 1.2; letter-spacing: -.04em; }
        .subheading { margin: 8px 0 0; color: var(--muted); font-size: 13px; line-height: 1.6; }
        .button {
            display: inline-flex; align-items: center; justify-content: center; gap: 8px;
            min-height: 39px; padding: 0 15px; border: 0; border-radius: 8px;
            background: var(--blue); color: white; font: inherit; font-size: 12px; font-weight: 700;
            cursor: pointer; box-shadow: 0 3px 8px #3867d626;
        }
        .button:hover { background: #2f59bd; }
        .button-secondary { background: var(--white); border: 1px solid var(--line); color: var(--ink); box-shadow: none; }
        .button-secondary:hover { background: #f8faff; }
        .stats-grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 16px; margin-bottom: 22px; }
        .stat-card, .panel, .form-card {
            background: var(--white); border: 1px solid var(--line); border-radius: 12px;
            box-shadow: 0 4px 16px #1c31500a;
        }
        .stat-card { display: flex; justify-content: space-between; align-items: flex-start; min-height: 128px; padding: 21px 22px; }
        .stat-label { color: var(--muted); font-size: 12px; font-weight: 600; }
        .stat-value { display: block; margin-top: 12px; color: var(--ink); font-size: 30px; font-weight: 750; letter-spacing: -.04em; }
        .stat-note { display: block; margin-top: 5px; color: #91a0b4; font-size: 11px; }
        .stat-icon {
            width: 40px; height: 40px; border-radius: 11px; display: grid; place-items: center;
            background: var(--blue-soft); color: var(--blue); font-size: 11px; font-weight: 800;
        }
        .stat-icon.green { background: var(--green-soft); color: var(--green); }
        .panel { overflow: hidden; }
        .panel-heading { display: flex; justify-content: space-between; align-items: center; gap: 12px; padding: 19px 22px; border-bottom: 1px solid var(--line); }
        .panel-title { margin: 0; color: var(--ink); font-size: 14px; font-weight: 750; }
        .panel-caption { margin: 5px 0 0; color: var(--muted); font-size: 11px; }
        .text-link { color: var(--blue); font-size: 11px; font-weight: 700; }
        .table-wrap { width: 100%; overflow-x: auto; }
        table { width: 100%; border-collapse: collapse; text-align: left; }
        th { padding: 12px 20px; background: #fafbfd; color: #8794a8; font-size: 9px; font-weight: 800; letter-spacing: .1em; text-transform: uppercase; }
        td { padding: 14px 20px; border-top: 1px solid #eef1f5; color: #35445c; font-size: 12px; }
        tbody tr:hover { background: #fbfcff; }
        .primary-cell { color: var(--ink); font-weight: 700; }
        .status {
            display: inline-flex; align-items: center; padding: 5px 9px; border-radius: 999px;
            background: var(--amber-soft); color: var(--amber); font-size: 10px; font-weight: 750; text-transform: capitalize;
        }
        .status.posted, .status.closed { background: var(--green-soft); color: var(--green); }
        .status.draft, .status.open { background: var(--amber-soft); color: var(--amber); }
        .filter-bar { display: flex; flex-wrap: wrap; align-items: end; gap: 12px; padding: 16px 22px; border-bottom: 1px solid var(--line); background: #fafbfd; }
        .filter-bar label { display: grid; gap: 6px; color: #8794a8; font-size: 9px; font-weight: 800; letter-spacing: .1em; text-transform: uppercase; }
        .filter-bar input, .filter-bar select { min-height: 36px; }
        .filter-bar .button { min-height: 36px; }
        .report-links { display: flex; flex-wrap: wrap; gap: 10px; align-items: center; }
        .report-links a { font-size: 11px; font-weight: 700; color: var(--blue); }
        .csv-link { font-size: 10px; font-weight: 750; color: var(--blue); }
        .admin-nav { margin-top: 20px; }
        .user-meta { color: var(--muted); font-size: 11px; line-height: 1.5; text-align: right; }
        .user-meta strong { display: block; color: var(--ink); font-size: 12px; }
        .role-badge { display: inline-flex; padding: 3px 7px; border-radius: 999px; background: var(--blue-soft); color: var(--blue); font-size: 9px; font-weight: 750; text-transform: uppercase; }
        .detail-cell { max-width: 360px; overflow-wrap: anywhere; color: #64748b; font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: 10px; }
        .action-stack { display: grid; gap: 7px; min-width: 150px; }
        .action-stack select, .action-stack input { min-height: 32px; font-size: 11px; }
        .action-stack .button { min-height: 31px; justify-self: start; }
        .field-hint { color: var(--muted); font-size: 11px; line-height: 1.5; }
        .active-label { color: var(--green); font-size: 11px; font-weight: 700; }
        .inactive-label { color: #8995a7; font-size: 11px; font-weight: 650; }
        .empty-state { padding: 34px 20px; text-align: center; color: var(--muted); font-size: 12px; }
        .empty-state strong { display: block; margin-bottom: 6px; color: var(--ink); font-size: 14px; }
        .notice { margin-bottom: 18px; padding: 14px 16px; border: 1px solid #f3dfa9; border-radius: 9px; background: #fff9e9; color: #785719; font-size: 12px; line-height: 1.6; }
        .form-card { width: min(500px, 100%); padding: 28px; }
        .form-card label { display: grid; gap: 8px; margin: 20px 0 16px; color: #526179; font-size: 12px; font-weight: 700; }
        input { width: 100%; min-height: 42px; padding: 0 12px; border: 1px solid #dfe5ee; border-radius: 8px; color: var(--ink); font: inherit; font-size: 13px; outline: none; }
        input:focus { border-color: #7090e0; box-shadow: 0 0 0 3px #3867d61a; }
        .login-wrap { display: grid; place-items: center; min-height: 440px; }
        .login-card { width: min(460px, 100%); padding: 30px; background: var(--white); border: 1px solid var(--line); border-radius: 14px; box-shadow: 0 12px 36px #1c315012; }
        .login-card .brand-mark { margin-bottom: 24px; }
        .row-actions { display: inline-flex; align-items: center; gap: 7px; }
        .row-actions button, .danger-link { min-height: 30px; padding: 0 9px; font-size: 10px; }
        .danger-link { color: #b54747; border-color: #f0dada; }
        .inline-edit { padding: 14px 18px; border-top: 1px solid var(--line); background: #fafbfd; }
        .inline-edit summary { color: var(--blue); cursor: pointer; font-size: 11px; font-weight: 700; }
        .form-grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 10px 14px; }
        .form-grid label { margin: 4px 0; }
        .form-grid .button { align-self: end; justify-self: start; }
        select { width: 100%; min-height: 42px; padding: 0 11px; border: 1px solid #dfe5ee; border-radius: 8px; background: white; color: var(--ink); font: inherit; font-size: 12px; }
        .cash-direction { display: inline-flex; align-items: center; padding: 5px 9px; border-radius: 999px; font-size: 10px; font-weight: 750; }
        .cash-in { color: var(--green); background: var(--green-soft); }
        .cash-out { color: #b54747; background: #fff0ef; }
        .amount { color: var(--ink); font-variant-numeric: tabular-nums; font-weight: 750; }
        @media (max-width: 820px) {
            .sidebar { width: 76px; flex-basis: 76px; padding: 20px 10px; }
            .brand { justify-content: center; padding: 0 0 28px; }
            .brand-copy, .nav-caption, .nav-text, .sidebar-foot { display: none; }
            .nav-link { justify-content: center; padding: 9px; }
            .nav-icon { width: 34px; height: 34px; }
            .topbar { height: 66px; padding: 0 22px; }
            .content { padding: 28px 22px 40px; }
        }
        @media (max-width: 560px) {
            .sidebar { width: 58px; flex-basis: 58px; padding: 16px 6px; }
            .brand-mark { width: 34px; height: 34px; }
            .topbar { padding: 0 14px; }
            .online { display: none; }
            .content { padding: 24px 14px 32px; }
            .page-heading { align-items: flex-start; flex-direction: column; }
            .stats-grid { grid-template-columns: 1fr; gap: 10px; }
            .stat-card { min-height: 112px; }
            .panel-heading { padding: 16px; }
            th, td { padding: 12px 14px; }
            .login-card { padding: 22px; }
            .form-grid { grid-template-columns: 1fr; }
        }
    "#;

    Ok(view! {
        <!DOCTYPE html>
        <html lang="en">
            <head>
                <meta charset="utf-8">
                <meta name="viewport" content="width=device-width, initial-scale=1">
                <meta name="theme-color" content="#172b4d">
                <title>"Ledgerly | Accounting"</title>
                <style>(STYLES)</style>
                topcoat::dev::script()
            </head>
            <body>
                <div class="app-shell">
                    <aside class="sidebar">
                        <a class="brand" href="/">
                            <span class="brand-mark">"L"</span>
                            <span class="brand-copy">
                                <span class="brand-name">"Ledgerly"</span>
                                <span class="brand-caption">"Accounting workspace"</span>
                            </span>
                        </a>
                        <p class="nav-caption">"WORKSPACE"</p>
                        <nav class="side-nav">
                            <a class="nav-link" href="/">
                                <span class="nav-icon">"OV"</span><span class="nav-text">"Overview"</span>
                            </a>
                            <a class="nav-link" href="/accounts">
                                <span class="nav-icon">"COA"</span><span class="nav-text">"Chart of Accounts"</span>
                            </a>
                            <a class="nav-link" href="/journals">
                                <span class="nav-icon">"JE"</span><span class="nav-text">"Journal Entries"</span>
                            </a>
                            <a class="nav-link" href="/cash-flows">
                                <span class="nav-icon">"CF"</span><span class="nav-text">"Cash In / Out"</span>
                            </a>
                            <a class="nav-link" href="/reports">
                                <span class="nav-icon">"RP"</span><span class="nav-text">"Reports"</span>
                            </a>
                            <a class="nav-link" href="/periods">
                                <span class="nav-icon">"PD"</span><span class="nav-text">"Periods"</span>
                            </a>
                        </nav>
                        if let Some(user) = &user {
                            <p class="nav-caption admin-nav">"ADMINISTRATION"</p>
                            <nav class="side-nav">
                                if user.role == "admin" {
                                    <a class="nav-link" href="/users">
                                        <span class="nav-icon">"US"</span><span class="nav-text">"Users"</span>
                                    </a>
                                    <a class="nav-link" href="/company">
                                        <span class="nav-icon">"CO"</span><span class="nav-text">"Company settings"</span>
                                    </a>
                                }
                                <a class="nav-link" href="/audit-logs">
                                    <span class="nav-icon">"AU"</span><span class="nav-text">"Audit trail"</span>
                                </a>
                            </nav>
                        }
                        <div class="sidebar-foot">"Simple accounting, clear numbers."</div>
                    </aside>
                    <div class="main-panel">
                        <header class="topbar">
                            <div>
                                <div class="topbar-label">"Accounting workspace"</div>
                                <div class="topbar-title">(company_name)</div>
                            </div>
                            <div class="topbar-right">
                                if let Some(user) = &user {
                                    <div class="user-meta">
                                        <strong>(user.email.clone())</strong>
                                        <span class="role-badge">(user.role.clone())</span>
                                    </div>
                                } else {
                                    <a class="text-link" href="/login">"Sign in"</a>
                                }
                                <span class="online"><span class="online-dot"></span>"System online"</span>
                                <span class="avatar">"L"</span>
                                if user.is_some() {
                                    <form method="POST" action=(href!(logout))>
                                        <button class="button button-secondary" type="submit">"Sign out"</button>
                                    </form>
                                }
                            </div>
                        </header>
                        <main class="content">(slot)</main>
                    </div>
                </div>
            </body>
        </html>
    })
}
