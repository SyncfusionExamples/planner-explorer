// SPDX-License-Identifier: Apache-2.0
//! File › Settings: a property sheet with two pages (spec 6.2 and 9).
//!
//! - **AI**: the OpenRouter API key (saved in Windows Credential Manager; only its last four characters are ever
//!   shown) with Test, which shows the key's label and remaining credit; the model (Auto, or one picked from
//!   OpenRouter's searchable model list, with a "Model id" box for typing an id when the list can't load); web
//!   access; the blend weights of the auto rule; and the Expand Spec instruction.
//! - **General**: reopening the last repo at startup and the default view.
//!
//! The key test and the model list run on background threads and report to the page with a posted message.

use crate::dialogs;
use crate::ids::*;
use crate::theme::{self, Kind, Surface};
use crate::util::{self, send};
use planner_core::ai::models::ModelInfo;
use planner_core::settings;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// The General page's values, owned by the app's preferences.
#[derive(Clone, Debug)]
pub struct General {
    pub reopen_last_repo: bool,
    pub view: String,
}

struct State {
    ai: settings::AiSettings,
    models: Vec<ModelInfo>,
    /// Indices into `models` for the list box rows.
    shown: Vec<usize>,
    general: General,
    applied: bool,
}

const ID_KEY_STATUS: i32 = 100;
const ID_KEY_EDIT: i32 = 101;
const ID_KEY_SAVE: i32 = 102;
const ID_KEY_REMOVE: i32 = 103;
const ID_KEY_TEST: i32 = 104;
const ID_KEY_RESULT: i32 = 105;
const ID_AUTO: i32 = 106;
const ID_PICK: i32 = 107;
const ID_SEARCH: i32 = 108;
const ID_MODELS: i32 = 109;
const ID_WEB: i32 = 110;
const ID_WIN: i32 = 111;
const ID_WOUT: i32 = 112;
const ID_EXPLAIN: i32 = 113;
const ID_LABEL: i32 = 114;
const ID_LIST_STATUS: i32 = 115;
const ID_MODEL_ID: i32 = 116;
const ID_MODEL_ID_LABEL: i32 = 117;
const ID_EXPAND_LABEL: i32 = 118;
const ID_EXPAND: i32 = 119;
const ID_EXPAND_NOTE: i32 = 120;
const ID_EXPAND_RESET: i32 = 121;
const ID_REOPEN: i32 = 200;
const ID_VIEW: i32 = 201;

/// Background results posted to the AI page.
enum Outcome {
    Key(Result<planner_core::ai::provider::KeyInfo, String>),
    Models(Result<Vec<ModelInfo>, String>),
}

/// Shows the sheet. Returns the General page's values when the user applied changes.
pub fn show(owner: HWND, general: General) -> Option<General> {
    let mut state = Box::new(State { ai: settings::load_ai_settings(), models: Vec::new(), shown: Vec::new(), general, applied: false });
    let ai_tpl = dialogs::template("AI", 300, 340, WS_CHILD.0);
    let gen_tpl = dialogs::template("General", 300, 340, WS_CHILD.0);
    let ai_title = util::wide("AI");
    let gen_title = util::wide("General");
    let sp = &mut *state as *mut State as isize;
    let mut pages = [
        PROPSHEETPAGEW {
            dwSize: std::mem::size_of::<PROPSHEETPAGEW>() as u32,
            dwFlags: PSP_DLGINDIRECT | PSP_USETITLE,
            hInstance: util::hinstance(),
            Anonymous1: PROPSHEETPAGEW_0 { pResource: ai_tpl.as_ptr() as *mut DLGTEMPLATE },
            pszTitle: PCWSTR(ai_title.as_ptr()),
            pfnDlgProc: Some(ai_proc),
            lParam: LPARAM(sp),
            ..Default::default()
        },
        PROPSHEETPAGEW {
            dwSize: std::mem::size_of::<PROPSHEETPAGEW>() as u32,
            dwFlags: PSP_DLGINDIRECT | PSP_USETITLE,
            hInstance: util::hinstance(),
            Anonymous1: PROPSHEETPAGEW_0 { pResource: gen_tpl.as_ptr() as *mut DLGTEMPLATE },
            pszTitle: PCWSTR(gen_title.as_ptr()),
            pfnDlgProc: Some(general_proc),
            lParam: LPARAM(sp),
            ..Default::default()
        },
    ];
    let caption = util::wide("Settings");
    let mut header = PROPSHEETHEADERW_V2 {
        dwSize: std::mem::size_of::<PROPSHEETHEADERW_V2>() as u32,
        dwFlags: PSH_PROPSHEETPAGE | PSH_NOCONTEXTHELP | PSH_NOAPPLYNOW,
        hwndParent: owner,
        hInstance: util::hinstance(),
        pszCaption: PCWSTR(caption.as_ptr()),
        nPages: pages.len() as u32,
        Anonymous3: PROPSHEETHEADERW_V2_2 { ppsp: pages.as_mut_ptr() },
        ..Default::default()
    };
    unsafe {
        PropertySheetW(&mut header);
    }
    state.applied.then(|| state.general.clone())
}

fn state_of(h: HWND) -> Option<&'static mut State> {
    let p = unsafe { GetWindowLongPtrW(h, GWLP_USERDATA) } as *mut State;
    (!p.is_null()).then(|| unsafe { &mut *p })
}

fn init_state(h: HWND, l: LPARAM) -> &'static mut State {
    let page = unsafe { &*(l.0 as *const PROPSHEETPAGEW) };
    unsafe {
        SetWindowLongPtrW(h, GWLP_USERDATA, page.lParam.0);
    }
    // The sheet (the page's parent) gets the dark title bar too.
    if let Ok(sheet) = unsafe { GetParent(h) } {
        theme::apply_frame(sheet, theme::is_dark());
    }
    unsafe { &mut *(page.lParam.0 as *mut State) }
}

fn child(h: HWND, id: i32) -> HWND {
    unsafe { GetDlgItem(Some(h), id).unwrap_or_default() }
}

fn make(h: HWND, class: PCWSTR, text: &str, style: WINDOW_STYLE, id: i32, rect: (i32, i32, i32, i32), name: &str) -> HWND {
    let c = util::create_child(class, text, style, WINDOW_EX_STYLE(0), h, id);
    util::move_window(c, rect.0, rect.1, rect.2, rect.3);
    util::set_font(c, theme::with(|t| t.font));
    if !name.is_empty() {
        util::set_accessible(c, name, &name.replace(' ', ""));
    }
    c
}

fn key_status_text() -> String {
    let s = settings::api_key_status();
    if s.present {
        format!("{} · ends in ••••{}", s.description, s.last4)
    } else {
        "No key yet. Get one at openrouter.ai/keys and paste it below.".to_string()
    }
}

unsafe extern "system" fn ai_proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> isize {
    let px = theme::px;
    match msg {
        WM_INITDIALOG => {
            let st = init_state(h, l);
            let cw = util::client_rect(h).right - px(24);
            let x = px(12);
            let button = WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32);
            let stat = windows::core::w!("STATIC");
            let btn = windows::core::w!("BUTTON");
            let edit = windows::core::w!("EDIT");
            let mut y = px(10);
            make(h, stat, "OpenRouter API key", WINDOW_STYLE(0), ID_LABEL, (x, y, cw, px(18)), "");
            y += px(20);
            make(h, stat, &key_status_text(), WINDOW_STYLE(0), ID_KEY_STATUS, (x, y, cw, px(18)), "Key status");
            y += px(22);
            let e = make(h, edit, "", WS_TABSTOP | WS_BORDER | WINDOW_STYLE((ES_AUTOHSCROLL | ES_PASSWORD) as u32), ID_KEY_EDIT, (x, y, cw - px(250), px(24)), "API key");
            theme::style_control(e, Kind::Cfd);
            let bx = x + cw - px(244);
            for (i, (id, t)) in [(ID_KEY_SAVE, "Save"), (ID_KEY_TEST, "Test"), (ID_KEY_REMOVE, "Remove")].iter().enumerate() {
                let b = make(h, btn, t, button, *id, (bx + i as i32 * px(82), y - px(1), px(76), px(26)), &format!("{t} key"));
                theme::style_control(b, Kind::Explorer);
            }
            y += px(30);
            make(h, stat, "", WINDOW_STYLE(0), ID_KEY_RESULT, (x, y, cw, px(36)), "Key test result");
            y += px(42);
            let auto = make(h, btn, "Auto (recommended): the cheaper of the newest Claude Sonnet and GPT Sol", WS_TABSTOP | WS_GROUP | WINDOW_STYLE(BS_AUTORADIOBUTTON as u32), ID_AUTO, (x, y, cw, px(22)), "Auto model");
            y += px(24);
            let pick = make(h, btn, "Use this model:", WS_TABSTOP | WINDOW_STYLE(BS_AUTORADIOBUTTON as u32), ID_PICK, (x, y, px(130), px(22)), "Use a specific model");
            // The search box starts empty, so the whole list shows (BUG-kind-narwhal-3X5U D5).
            let search = make(h, edit, "", WS_TABSTOP | WS_BORDER | WINDOW_STYLE(ES_AUTOHSCROLL as u32), ID_SEARCH, (x + px(136), y, cw - px(136), px(24)), "Search models");
            theme::style_control(search, Kind::Cfd);
            y += px(28);
            // Loading and errors show here, never as list rows.
            make(h, stat, "", WINDOW_STYLE(0), ID_LIST_STATUS, (x, y, cw, px(18)), "Model list status");
            y += px(20);
            let list = make(h, windows::core::w!("LISTBOX"), "", WS_TABSTOP | WS_BORDER | WS_VSCROLL | WINDOW_STYLE((LBS_NOTIFY | LBS_NOINTEGRALHEIGHT) as u32), ID_MODELS, (x, y, cw, px(100)), "Models");
            theme::style_control(list, Kind::Explorer);
            y += px(104);
            // Typing an id is only for when the list can't load (offline).
            make(h, stat, "Model id:", WINDOW_STYLE(0), ID_MODEL_ID_LABEL, (x, y + px(3), px(70), px(20)), "");
            let model_id = make(h, edit, if st.ai.is_auto() { "" } else { st.ai.model.as_str() }, WS_TABSTOP | WS_BORDER | WINDOW_STYLE(ES_AUTOHSCROLL as u32), ID_MODEL_ID, (x + px(74), y, cw - px(74), px(24)), "Model id");
            theme::style_control(model_id, Kind::Cfd);
            util::enable(model_id, false);
            y += px(30);
            let web = make(h, btn, "Web access: let the assistant search the web (OpenRouter web plugin)", WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32), ID_WEB, (x, y, cw, px(22)), "Web access");
            y += px(28);
            make(h, stat, "Blend weights (input : output) for the auto price comparison:", WINDOW_STYLE(0), ID_LABEL + 1, (x, y + px(3), cw - px(150), px(20)), "");
            let win = make(h, edit, &format!("{}", st.ai.blend_input_weight), WS_TABSTOP | WS_BORDER, ID_WIN, (x + cw - px(140), y, px(60), px(24)), "Input weight");
            let wout = make(h, edit, &format!("{}", st.ai.blend_output_weight), WS_TABSTOP | WS_BORDER, ID_WOUT, (x + cw - px(70), y, px(60), px(24)), "Output weight");
            theme::style_control(win, Kind::Cfd);
            theme::style_control(wout, Kind::Cfd);
            y += px(30);
            make(h, stat, &planner_core::ai::auto_model_explanation(), WINDOW_STYLE(0), ID_EXPLAIN, (x, y, cw, px(48)), "Auto rule");
            y += px(54);
            // The Expand Spec instruction (FEAT-fair-clover-UR5X), saved on Apply/OK.
            make(h, stat, "Expand Spec instruction", WINDOW_STYLE(0), ID_EXPAND_LABEL, (x, y, cw, px(18)), "");
            y += px(20);
            let expand = make(
                h,
                edit,
                &st.ai.expand_instruction_or_default(),
                WS_TABSTOP | WS_BORDER | WS_VSCROLL | WINDOW_STYLE((ES_MULTILINE | ES_WANTRETURN | ES_AUTOVSCROLL) as u32),
                ID_EXPAND,
                (x, y, cw, px(88)),
                "Expand Spec instruction",
            );
            theme::style_control(expand, Kind::Explorer);
            y += px(92);
            make(h, stat, "Sent when you click Expand Spec. The file name and the editing rules are added automatically.", WINDOW_STYLE(0), ID_EXPAND_NOTE, (x, y, cw - px(140), px(34)), "");
            let reset = make(h, btn, "Reset to Default", button, ID_EXPAND_RESET, (x + cw - px(130), y, px(130), px(26)), "Reset to Default");
            theme::style_control(reset, Kind::Explorer);
            for c in [auto, pick, web] {
                theme::style_control(c, Kind::CheckLike);
            }
            send(if st.ai.is_auto() { auto } else { pick }, BM_SETCHECK, 1, 0);
            send(web, BM_SETCHECK, st.ai.web_access as usize, 0);
            fetch_models(h);
            1
        }
        WM_COMMAND => {
            let id = util::loword(w.0) as i32;
            let code = util::hiword(w.0) as u32;
            let Some(st) = state_of(h) else { return 0 };
            match id {
                ID_KEY_SAVE if code == BN_CLICKED => {
                    match settings::save_api_key(util::get_text(child(h, ID_KEY_EDIT))) {
                        Ok(()) => {
                            util::set_text(child(h, ID_KEY_EDIT), "");
                            util::set_text(child(h, ID_KEY_RESULT), "Saved.");
                        }
                        Err(e) => util::set_text(child(h, ID_KEY_RESULT), &e.to_string()),
                    }
                    util::set_text(child(h, ID_KEY_STATUS), &key_status_text());
                }
                ID_KEY_REMOVE if code == BN_CLICKED => {
                    if util::confirm(h, "Remove the OpenRouter API key from Windows Credential Manager?") {
                        let r = settings::delete_api_key();
                        util::set_text(child(h, ID_KEY_RESULT), &r.map(|_| "Removed.".to_string()).unwrap_or_else(|e| e.to_string()));
                        util::set_text(child(h, ID_KEY_STATUS), &key_status_text());
                    }
                }
                ID_KEY_TEST if code == BN_CLICKED => {
                    let typed = util::get_text(child(h, ID_KEY_EDIT));
                    util::set_text(child(h, ID_KEY_RESULT), "Testing…");
                    let target = h.0 as isize;
                    std::thread::spawn(move || {
                        let r = planner_core::ai::test_key_blocking((!typed.trim().is_empty()).then_some(typed)).map_err(|e| e.message);
                        post_outcome(target, Outcome::Key(r));
                    });
                }
                ID_SEARCH if code == EN_CHANGE => {
                    fill_models(h, st);
                }
                ID_MODELS if code == LBN_SELCHANGE => {
                    send(child(h, ID_PICK), BM_SETCHECK, 1, 0);
                    send(child(h, ID_AUTO), BM_SETCHECK, 0, 0);
                }
                // Auto drops the list selection: a selected row means a picked model (see `apply_ai`).
                ID_AUTO if code == BN_CLICKED => {
                    send(child(h, ID_MODELS), LB_SETCURSEL, usize::MAX, 0);
                }
                ID_EXPAND_RESET if code == BN_CLICKED => {
                    util::set_text(child(h, ID_EXPAND), settings::DEFAULT_EXPAND_INSTRUCTION);
                }
                _ => {}
            }
            0
        }
        WM_APP_SETTINGS_RESULT => {
            let outcome = unsafe { Box::from_raw(l.0 as *mut Outcome) };
            let Some(st) = state_of(h) else { return 0 };
            match *outcome {
                Outcome::Key(Ok(k)) => {
                    let credit = k.limit_remaining.map(|c| format!("${c:.2} credit left")).unwrap_or_else(|| "no credit limit".into());
                    let label = if k.label.is_empty() { "(no label)".to_string() } else { k.label };
                    util::set_text(child(h, ID_KEY_RESULT), &format!("✓ Key works: {label} · {credit} · ${:.2} used", k.usage));
                }
                Outcome::Key(Err(e)) => util::set_text(child(h, ID_KEY_RESULT), &format!("✗ {e}")),
                Outcome::Models(Ok(list)) => {
                    st.models = list;
                    util::set_text(child(h, ID_LIST_STATUS), &format!("{} models on OpenRouter.", st.models.len()));
                    util::enable(child(h, ID_MODEL_ID), false);
                    fill_models(h, st);
                }
                Outcome::Models(Err(e)) => {
                    send(child(h, ID_MODELS), LB_RESETCONTENT, 0, 0);
                    util::set_text(child(h, ID_LIST_STATUS), &format!("Couldn't load OpenRouter's model list: {e} Type a model id below instead."));
                    util::enable(child(h, ID_MODEL_ID), true);
                }
            }
            1
        }
        WM_NOTIFY => {
            let nm = unsafe { &*(l.0 as *const NMHDR) };
            if nm.code == PSN_APPLY {
                if let Some(st) = state_of(h) {
                    apply_ai(h, st);
                }
                unsafe {
                    SetWindowLongPtrW(h, WINDOW_LONG_PTR_INDEX(DWLP_MSGRESULT as i32), PSNRET_NOERROR as isize);
                }
                return 1;
            }
            0
        }
        m if theme::is_ctl_color(m) => theme::ctl_color(m, w, Surface::Window).0,
        WM_ERASEBKGND => {
            let r = util::client_rect(h);
            theme::fill(windows::Win32::Graphics::Gdi::HDC(w.0 as *mut _), &r, theme::palette().window);
            1
        }
        _ => 0,
    }
}

fn post_outcome(target: isize, o: Outcome) {
    let p = Box::into_raw(Box::new(o));
    if !util::post(HWND(target as *mut _), WM_APP_SETTINGS_RESULT, 0, p as isize) {
        // The page is gone.
        drop(unsafe { Box::from_raw(p) });
    }
}

fn fetch_models(h: HWND) {
    util::set_text(child(h, ID_LIST_STATUS), "Loading OpenRouter's model list…");
    let target = h.0 as isize;
    std::thread::spawn(move || {
        let r = planner_core::ai::model_list_blocking().map_err(|e| e.message);
        post_outcome(target, Outcome::Models(r));
    });
}

fn fill_models(h: HWND, st: &mut State) {
    let list = child(h, ID_MODELS);
    let q = util::get_text(child(h, ID_SEARCH)).to_lowercase();
    send(list, LB_RESETCONTENT, 0, 0);
    st.shown.clear();
    let mut current = None;
    for (i, m) in st.models.iter().enumerate() {
        if !q.is_empty() && !m.id.to_lowercase().contains(&q) && !m.name.to_lowercase().contains(&q) {
            continue;
        }
        let line = format!("{} — {} — ${:.2} / ${:.2} per M tokens", m.name, m.id, m.prompt_price * 1e6, m.completion_price * 1e6);
        let w = util::wide(&line);
        send(list, LB_ADDSTRING, 0, w.as_ptr() as isize);
        if m.id == st.ai.model {
            current = Some(st.shown.len());
        }
        st.shown.push(i);
    }
    // The current model is selected and scrolled into view, unless Auto is checked (a selected row means a pick).
    let auto = send(child(h, ID_AUTO), BM_GETCHECK, 0, 0) == 1;
    if let Some(c) = current.filter(|_| !auto) {
        send(list, LB_SETCURSEL, c, 0);
        send(list, LB_SETTOPINDEX, c.saturating_sub(2), 0);
    }
}

fn apply_ai(h: HWND, st: &mut State) {
    let mut ai = st.ai.clone();
    // A selected row wins: clicking Auto clears the selection, and a row selected without a click (UI Automation's
    // Select, as screen readers use it) sends no LBN_SELCHANGE, so the Auto radio may still be checked.
    let sel = send(child(h, ID_MODELS), LB_GETCURSEL, 0, 0);
    if let Some(m) = (sel >= 0).then(|| st.shown.get(sel as usize).and_then(|i| st.models.get(*i))).flatten() {
        ai.model = m.id.clone();
    } else if send(child(h, ID_AUTO), BM_GETCHECK, 0, 0) == 1 {
        ai.model = "auto".into();
    } else {
        // A typed id, only when the list couldn't load (offline).
        let id_box = child(h, ID_MODEL_ID);
        let typed = util::get_text(id_box).trim().to_string();
        if unsafe { windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(id_box) }.as_bool() && typed.contains('/') {
            ai.model = typed;
        }
    }
    ai.web_access = send(child(h, ID_WEB), BM_GETCHECK, 0, 0) == 1;
    let instruction = util::get_text(child(h, ID_EXPAND)).replace("\r\n", "\n").trim().to_string();
    ai.expand_instruction = if instruction.is_empty() { settings::DEFAULT_EXPAND_INSTRUCTION.to_string() } else { instruction };
    let num = |id: i32, default: f64| util::get_text(child(h, id)).trim().parse::<f64>().ok().filter(|v| *v >= 0.0).unwrap_or(default);
    ai.blend_input_weight = num(ID_WIN, ai.blend_input_weight);
    ai.blend_output_weight = num(ID_WOUT, ai.blend_output_weight);
    if ai.blend_input_weight + ai.blend_output_weight <= 0.0 {
        ai.blend_input_weight = 3.0;
        ai.blend_output_weight = 1.0;
    }
    if let Err(e) = settings::save_ai_settings(ai.clone()) {
        util::error(h, &e.to_string());
    }
    st.ai = ai;
    st.applied = true;
    util::post(crate::app::main_hwnd(), WM_APP_SETTINGS_CHANGED, 0, 0);
}

unsafe extern "system" fn general_proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> isize {
    let px = theme::px;
    match msg {
        WM_INITDIALOG => {
            let st = init_state(h, l);
            let cw = util::client_rect(h).right - px(24);
            let x = px(12);
            let reopen = make(h, windows::core::w!("BUTTON"), "Reopen the last repository at startup", WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32), ID_REOPEN, (x, px(12), cw, px(22)), "Reopen last repository");
            theme::style_control(reopen, Kind::CheckLike);
            send(reopen, BM_SETCHECK, st.general.reopen_last_repo as usize, 0);
            make(h, windows::core::w!("STATIC"), "Default view:", WINDOW_STYLE(0), ID_LABEL, (x, px(48), px(100), px(20)), "");
            let combo = make(h, windows::core::w!("COMBOBOX"), "", WS_TABSTOP | WINDOW_STYLE(CBS_DROPDOWNLIST as u32), ID_VIEW, (x + px(104), px(44), px(140), px(200)), "Default view");
            theme::style_control(combo, Kind::Cfd);
            for s in ["Source", "Split", "Preview"] {
                let wv = util::wide(s);
                send(combo, CB_ADDSTRING, 0, wv.as_ptr() as isize);
            }
            let sel = match st.general.view.as_str() {
                "split" => 1,
                "preview" => 2,
                _ => 0,
            };
            send(combo, CB_SETCURSEL, sel, 0);
            make(
                h,
                windows::core::w!("STATIC"),
                "Light and dark mode follow Windows (Settings › Personalization › Colors).\r\nSettings are stored in %APPDATA%\\Syncfusion\\PlannerExplorer\\config; the API key in Windows Credential Manager.",
                WINDOW_STYLE(0),
                ID_LABEL + 1,
                (x, px(84), cw, px(60)),
                "",
            );
            1
        }
        WM_NOTIFY => {
            let nm = unsafe { &*(l.0 as *const NMHDR) };
            if nm.code == PSN_APPLY {
                if let Some(st) = state_of(h) {
                    st.general.reopen_last_repo = send(child(h, ID_REOPEN), BM_GETCHECK, 0, 0) == 1;
                    st.general.view = ["source", "split", "preview"][send(child(h, ID_VIEW), CB_GETCURSEL, 0, 0).clamp(0, 2) as usize].into();
                    st.applied = true;
                }
                unsafe {
                    SetWindowLongPtrW(h, WINDOW_LONG_PTR_INDEX(DWLP_MSGRESULT as i32), PSNRET_NOERROR as isize);
                }
                return 1;
            }
            0
        }
        m if theme::is_ctl_color(m) => theme::ctl_color(m, w, Surface::Window).0,
        WM_ERASEBKGND => {
            let r = util::client_rect(h);
            theme::fill(windows::Win32::Graphics::Gdi::HDC(w.0 as *mut _), &r, theme::palette().window);
            1
        }
        _ => 0,
    }
}
