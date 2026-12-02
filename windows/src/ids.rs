// SPDX-License-Identifier: Apache-2.0
//! Control ids, menu command ids, private window messages and timer ids.
//!
//! Every control has a unique id. UI Automation reports a Win32 control's id as its AutomationId when no other
//! is set, and `util::set_accessible` also sets a readable AutomationId and Name on each control.

use windows::Win32::UI::WindowsAndMessaging::WM_APP;

// ----- private messages -----

/// Something was pushed to the UI inbox (`app::push_event`); drain it.
pub const WM_APP_INBOX: u32 = WM_APP + 1;
/// Re-run the layout (posted when a resize arrived while the app state was busy).
pub const WM_APP_RELAYOUT: u32 = WM_APP + 2;
/// Settings were saved in the Settings dialog.
pub const WM_APP_SETTINGS_CHANGED: u32 = WM_APP + 3;
/// The key test or model list of the Settings dialog finished (lParam: a boxed result, owned by the receiver).
pub const WM_APP_SETTINGS_RESULT: u32 = WM_APP + 4;

// ----- timers -----

pub const TIMER_HIGHLIGHT: usize = 1;
pub const TIMER_PREVIEW: usize = 2;
pub const TIMER_AUTOSAVE: usize = 3;
pub const TIMER_ASSISTANT: usize = 4;
pub const TIMER_INBOX: usize = 5;
pub const TIMER_SCROLL_SYNC: usize = 6;
pub const TIMER_STATUS: usize = 7;

// ----- controls -----

pub const IDC_REBAR: i32 = 100;
pub const IDC_TOOLBAR: i32 = 101;
pub const IDC_STATUS: i32 = 102;
pub const IDC_BANNER: i32 = 103;
pub const IDC_BANNER_TEXT: i32 = 104;
pub const IDC_BANNER_BUTTON: i32 = 105;
pub const IDC_BANNER_CLOSE: i32 = 106;

pub const IDC_SIDEBAR: i32 = 110;
pub const IDC_SIDEBAR_TABS: i32 = 111;
pub const IDC_TREE: i32 = 112;
pub const IDC_FAVORITES: i32 = 113;
pub const IDC_RECENTS: i32 = 114;

pub const IDC_ITEMS_PANEL: i32 = 120;
pub const IDC_FILTER_LABEL: i32 = 121;
pub const IDC_FILTER: i32 = 122;
pub const IDC_ITEM_LIST: i32 = 123;

pub const IDC_DOC_PANEL: i32 = 130;
pub const IDC_DOC_TABS: i32 = 131;
pub const IDC_HEADER_ID: i32 = 132;
pub const IDC_HEADER_TITLE: i32 = 133;
pub const IDC_HEADER_STATUS_LABEL: i32 = 134;
pub const IDC_HEADER_STATUS: i32 = 135;
pub const IDC_HEADER_PRIORITY_LABEL: i32 = 136;
pub const IDC_HEADER_PRIORITY: i32 = 137;
pub const IDC_HEADER_APPROVAL: i32 = 138;
pub const IDC_HEADER_PROGRESS: i32 = 139;
pub const IDC_PAGE_TABS: i32 = 140;
pub const IDC_EDITOR: i32 = 141;
pub const IDC_EMPTY_LABEL: i32 = 143;
pub const IDC_WEBVIEW_MISSING: i32 = 144;

pub const IDC_ATT_LIST: i32 = 150;
pub const IDC_ATT_ADD: i32 = 151;
pub const IDC_ATT_OPEN: i32 = 152;
pub const IDC_ATT_REVEAL: i32 = 153;
pub const IDC_ATT_INSERT: i32 = 154;
pub const IDC_ATT_DESCRIBE: i32 = 155;
pub const IDC_ATT_RENAME: i32 = 156;
pub const IDC_ATT_REMOVE: i32 = 157;
pub const IDC_ATT_HINT: i32 = 158;

pub const IDC_ASSIST_PANEL: i32 = 160;
pub const IDC_ASSIST_MODEL: i32 = 161;
pub const IDC_ASSIST_WEB: i32 = 162;
pub const IDC_ASSIST_COST: i32 = 163;
pub const IDC_ASSIST_NEW: i32 = 164;
pub const IDC_ASSIST_COMPLETE: i32 = 165;
pub const IDC_ASSIST_PROGRESS: i32 = 166;
pub const IDC_ASSIST_FOLDER: i32 = 167;
pub const IDC_ASSIST_TRANSCRIPT: i32 = 168;
pub const IDC_ASSIST_INPUT: i32 = 169;
pub const IDC_ASSIST_SEND: i32 = 170;
pub const IDC_ASSIST_STOP: i32 = 173;
pub const IDC_ASSIST_RETRY: i32 = 174;
pub const IDC_ASSIST_ERRLINK: i32 = 175;
pub const IDC_ASSIST_NOKEY_TEXT: i32 = 176;
pub const IDC_ASSIST_NOKEY_LINK: i32 = 177;
pub const IDC_ASSIST_NOKEY_EDIT: i32 = 178;
pub const IDC_ASSIST_NOKEY_SAVE: i32 = 179;
pub const IDC_ASSIST_TITLE: i32 = 180;
pub const IDC_ASSIST_SUBMIT: i32 = 181;
pub const IDC_ASSIST_REVIEW: i32 = 182;
/// The "Custom instructions" caption above the message box.
pub const IDC_ASSIST_CAPTION: i32 = 183;
/// Question cards: group boxes, radio buttons and "Other" edits get ids from this base upwards.
pub const IDC_QUESTION_BASE: i32 = 2000;
pub const IDC_QUESTION_LAST: i32 = 2999;

pub const IDC_SPLIT_SIDEBAR: i32 = 190;
pub const IDC_SPLIT_LIST: i32 = 191;
pub const IDC_SPLIT_ASSIST: i32 = 192;
pub const IDC_SPLIT_EDITOR: i32 = 193;
/// The horizontal splitter above the assistant's message box (FEAT-sunny-swan-RE5T).
pub const IDC_SPLIT_COMPOSER: i32 = 194;

/// The editor action strip under the editor (FEAT-fair-clover-UR5X).
pub const IDC_STRIP: i32 = 3000;
pub const IDC_STRIP_IMAGE: i32 = 3001;
pub const IDC_STRIP_ZIP: i32 = 3002;
pub const IDC_STRIP_OFFICE: i32 = 3003;
pub const IDC_STRIP_PDF: i32 = 3004;
pub const IDC_STRIP_MARKDOWN: i32 = 3005;
pub const IDC_STRIP_LOG: i32 = 3006;
pub const IDC_STRIP_EXPAND: i32 = 3007;
pub const IDC_STRIP_SEP: i32 = 3008;
pub const IDC_STRIP_DIVIDER: i32 = 3009;
/// The quick actions' tooltips in the item list panel.
pub const IDC_ITEMS_TOOLTIP: i32 = 3010;

// ----- menu and toolbar commands -----

pub const CMD_OPEN_REPO: u16 = 1001;
pub const CMD_SAVE: u16 = 1002;
pub const CMD_CLOSE_TAB: u16 = 1003;
pub const CMD_SETTINGS: u16 = 1004;
pub const CMD_EXIT: u16 = 1005;
pub const CMD_ADD_FAVORITE: u16 = 1006;
pub const CMD_REFRESH: u16 = 1007;
pub const CMD_REVEAL_REPO: u16 = 1008;
/// Recent repos in the File menu: CMD_RECENT_BASE + index.
pub const CMD_RECENT_BASE: u16 = 1100;

pub const CMD_UNDO: u16 = 1201;
pub const CMD_REDO: u16 = 1202;
pub const CMD_CUT: u16 = 1203;
pub const CMD_COPY: u16 = 1204;
pub const CMD_PASTE: u16 = 1205;
pub const CMD_SELECT_ALL: u16 = 1206;
pub const CMD_FIND: u16 = 1207;
pub const CMD_REPLACE: u16 = 1208;
pub const CMD_FIND_NEXT: u16 = 1209;
pub const CMD_TOGGLE_TASK: u16 = 1210;
pub const CMD_ADD_ATTACHMENT: u16 = 1211;

pub const CMD_VIEW_SOURCE: u16 = 1301;
pub const CMD_VIEW_SPLIT: u16 = 1302;
pub const CMD_VIEW_PREVIEW: u16 = 1303;
/// Ctrl+/ : Preview, or back to Source.
pub const CMD_TOGGLE_PREVIEW: u16 = 1304;
/// Ctrl+Shift+/ : Split, or back to Source.
pub const CMD_TOGGLE_SPLIT: u16 = 1305;
pub const CMD_HIDE_DONE: u16 = 1306;
pub const CMD_FILTER_ALL: u16 = 1307;
pub const CMD_FILTER_OPEN: u16 = 1308;
pub const CMD_FILTER_DONE: u16 = 1309;
pub const CMD_TOGGLE_ASSISTANT: u16 = 1310;
pub const CMD_SHOW_ATTACHMENTS: u16 = 1311;
pub const CMD_SHOW_DOCUMENT: u16 = 1312;

pub const CMD_NEW_MENU: u16 = 1400;
pub const CMD_NEW_FEATURE: u16 = 1401;
pub const CMD_NEW_BUG: u16 = 1402;
pub const CMD_NEW_TASK: u16 = 1403;
pub const CMD_APPROVE: u16 = 1404;
pub const CMD_REVOKE: u16 = 1405;
pub const CMD_VERIFY: u16 = 1406;
pub const CMD_OPEN_SPEC: u16 = 1407;
pub const CMD_REVEAL_ITEM: u16 = 1408;
pub const CMD_NEW_ID: u16 = 1409;
pub const CMD_COMPLETE_AI: u16 = 1410;
pub const CMD_CHECK_PROGRESS: u16 = 1411;
pub const CMD_CHECK_FOLDER: u16 = 1412;
pub const CMD_OPEN_ITEM: u16 = 1413;
pub const CMD_EXPAND_SPEC: u16 = 1414;
/// Item › Status › … : CMD_STATUS_BASE + index into the type's statuses.
pub const CMD_STATUS_BASE: u16 = 1450;
/// Item › Priority › … : CMD_PRIORITY_BASE + index.
pub const CMD_PRIORITY_BASE: u16 = 1480;

pub const CMD_SET_UP: u16 = 1501;
pub const CMD_MOVE_PLANS: u16 = 1502;
pub const CMD_REMOVE_FAVORITE: u16 = 1503;
pub const CMD_REMOVE_RECENT: u16 = 1504;
pub const CMD_CLEAR_RECENTS: u16 = 1505;

pub const CMD_LICENSES: u16 = 1601;
pub const CMD_ABOUT: u16 = 1602;

/// The toolbar's Approve button (approve or revoke, depending on the item).
pub const CMD_APPROVE_TOGGLE: u16 = 1701;
