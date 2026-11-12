"use strict";

const TOKEN = document.querySelector('meta[name="pushpak-token"]').content;
const SVG_NS = "http://www.w3.org/2000/svg";
const PULL_TRIGGER_PX = 70;
const TOAST_MS = 3200;
const USAGE_WARN_PCT = 70;
const DRAG_CLOSE_PX = 110;
const DRAG_FLICK_PX = 30;
const DRAG_FLICK_SPEED = 0.6;
const DRAWER_ANIMATION_MS = 300;
const UP_NEXT_COUNT = 3;
const CLOCK_TICK_MS = 30000;
const MORNING_ENDS_AT = 12;
const AFTERNOON_ENDS_AT = 18;

const ICONS = {
  home: ["M3 10.5 12 3l9 7.5V20a1 1 0 0 1-1 1h-5v-6h-6v6H4a1 1 0 0 1-1-1z"],
  board: ["M4 4h6v8H4z", "M14 4h6v5h-6z", "M14 13h6v7h-6z", "M4 16h6v4H4z"],
  inbox: ["M3 13h5l2 3h4l2-3h5", "M5.5 5h13L21 13v6a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1v-6z"],
  user: ["M12 12a4 4 0 1 0 0-8 4 4 0 0 0 0 8z", "M4 21a8 8 0 0 1 16 0"],
  plus: ["M12 5v14", "M5 12h14"],
  refresh: ["M20 12a8 8 0 1 1-2.34-5.66", "M20 4v5h-5"],
  chevron: ["M9 6l6 6-6 6"],
  close: ["M6 6l12 12", "M18 6 6 18"],
  external: ["M14 4h6v6", "M20 4l-9 9", "M18 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5"],
  arrow: ["M5 12h14", "M13 6l6 6-6 6"],
  plane: ["M21 3 10 14", "M21 3l-7 18-4-7-7-4z"],
  bolt: ["M13 3 5 14h6l-1 7 8-11h-6z"],
  shield: ["M12 3 4 6v6c0 5 3.5 8 8 9 4.5-1 8-4 8-9V6z"],
  compass: ["M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18z", "M15.5 8.5l-2 5-5 2 2-5z"],
  bell: ["M6 16v-5a6 6 0 0 1 12 0v5l2 2H4z", "M10 21h4"],
  check: ["M5 12.5l4.5 4.5L19 7"],
  list: ["M9 6h11", "M9 12h11", "M9 18h11", "M4.5 6h.01", "M4.5 12h.01", "M4.5 18h.01"],
  alert: ["M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18z", "M12 7.5V13", "M12 16.5v.01"],
  eye: ["M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7S2 12 2 12z", "M12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6z"],
  terminal: ["M4 5h16v14H4z", "M8 10l3 2-3 2", "M13 15h3"],
  play: ["M7 5v14l12-7z"],
  stop: ["M7 7h10v10H7z"],
  search: ["M11 18a7 7 0 1 0 0-14 7 7 0 0 0 0 14z", "M20 20l-4-4"],
  panel: ["M4 4h16v16H4z", "M15 4v16"],
  sparkle: ["M12 3v4", "M12 17v4", "M3 12h4", "M17 12h4", "M6 6l2.5 2.5", "M15.5 15.5 18 18", "M6 18l2.5-2.5", "M15.5 8.5 18 6"],
};

const TABS = [
  { key: "home", title: "Home", icon: "home" },
  { key: "board", title: "Board", icon: "board" },
  { key: "inbox", title: "Inbox", icon: "inbox" },
  { key: "account", title: "Account", icon: "user" },
];

const COLUMNS = [
  { key: "todo", title: "To do", icon: "list", color: "--blue" },
  { key: "running", title: "Running", icon: "bolt", color: "--green" },
  { key: "needs_you", title: "Needs you", icon: "alert", color: "--yellow" },
  { key: "review", title: "Review", icon: "eye", color: "--purple" },
  { key: "done", title: "Done", icon: "check", color: "--muted" },
];

const AUTONOMY = {
  ask: { label: "Ask first", icon: "shield", color: "--yellow", about: "Every outward step waits for you." },
  autopilot: { label: "Autopilot", icon: "compass", color: "--cyan", about: "Routine steps run; risky ones still ask." },
  autonomous: { label: "Autonomous", icon: "bolt", color: "--red", about: "Workers act without asking." },
};

const SOURCES = {
  github: { mark: "GH", color: "--text", name: "GitHub" },
  jira: { mark: "JIRA", color: "--blue", name: "Jira" },
  slack: { mark: "SLACK", color: "--purple", name: "Slack" },
  gmail: { mark: "MAIL", color: "--red", name: "Gmail" },
  own: { mark: "MINE", color: "--green", name: "Your idea" },
};
const UNKNOWN_SOURCE = { mark: "··", color: "--muted", name: "Card" };

const STATE_COLORS = {
  needs_you: "--yellow",
  running: "--green",
  queued: "--cyan",
  review: "--purple",
  inbox: "--blue",
  stopped: "--orange",
  failed: "--red",
  done: "--muted",
};

const BOARD_STORAGE_KEY = "pushpak-board";
const MAIN_BOARD = "main";
const SOURCE_CHIPS = ["github", "jira", "slack", "gmail"];

function storedBoard() {
  try {
    return localStorage.getItem(BOARD_STORAGE_KEY) || MAIN_BOARD;
  } catch {
    return MAIN_BOARD;
  }
}

function storeBoard(key) {
  try {
    localStorage.setItem(BOARD_STORAGE_KEY, key);
  } catch {
    return;
  }
}

const ui = {
  board: storedBoard(),
  filter: "",
  snap: null,
  tab: "home",
  column: "todo",
  columnChosen: false,
  overlay: null,
  overlayPushed: false,
  detail: null,
  screen: "",
  stream: null,
  watching: null,
  offline: false,
  denyNoteFor: null,
};

function $(id) {
  return document.getElementById(id);
}

function h(tag, props, ...children) {
  const el = document.createElement(tag);
  for (const [key, value] of Object.entries(props || {})) {
    if (value === undefined || value === null || value === false) continue;
    if (key.startsWith("on")) el.addEventListener(key.slice(2), value);
    else if (key === "class") el.className = value;
    else if (key === "style") el.style.cssText = value;
    else el.setAttribute(key, value === true ? "" : value);
  }
  for (const child of children.flat(Infinity)) {
    if (child === undefined || child === null || child === false) continue;
    el.append(child instanceof Node ? child : document.createTextNode(String(child)));
  }
  return el;
}

function icon(name, size = 24, extraClass = "") {
  const svg = document.createElementNS(SVG_NS, "svg");
  const attributes = {
    viewBox: "0 0 24 24",
    width: size,
    height: size,
    fill: "none",
    stroke: "currentColor",
    "stroke-width": 2,
    "stroke-linecap": "round",
    "stroke-linejoin": "round",
    "aria-hidden": "true",
    class: `ic ${extraClass}`.trim(),
  };
  for (const [key, value] of Object.entries(attributes)) svg.setAttribute(key, value);
  for (const d of ICONS[name] || []) {
    const path = document.createElementNS(SVG_NS, "path");
    path.setAttribute("d", d);
    svg.append(path);
  }
  return svg;
}

function tone(color) {
  return `--tone:var(${color})`;
}

function sourceOf(source) {
  return SOURCES[source] || UNKNOWN_SOURCE;
}

function shortTool(name) {
  return name.split("__").pop();
}

function ago(stamp) {
  if (!stamp) return "";
  const seconds = Math.max(0, (Date.now() - new Date(stamp).getTime()) / 1000);
  if (seconds < 60) return "just now";
  if (seconds < 3600) return `${Math.floor(seconds / 60)}m ago`;
  if (seconds < 86400) return `${Math.floor(seconds / 3600)}h ago`;
  return `${Math.floor(seconds / 86400)}d ago`;
}

function clock(stamp) {
  const at = new Date(stamp);
  if (Number.isNaN(at.getTime())) return stamp || "";
  return at.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
}

function greeting() {
  const hour = new Date().getHours();
  if (hour < MORNING_ENDS_AT) return "Good morning";
  if (hour < AFTERNOON_ENDS_AT) return "Good afternoon";
  return "Good evening";
}

function boards() {
  return ui.snap?.boards || [];
}

function manyBoards() {
  return boards().length > 1;
}

function currentBoard() {
  const all = boards();
  return all.find((board) => board.key === ui.board) || all.find((board) => board.key === MAIN_BOARD) || all[0] || null;
}

function onBoard(card) {
  return (card.board || MAIN_BOARD) === (currentBoard()?.key || MAIN_BOARD);
}

function parseFilter(text) {
  return (text || "").split(/\s+/).filter(Boolean).map((token) => {
    const negated = token.length > 1 && token.startsWith("-");
    const rest = negated ? token.slice(1) : token;
    const colon = rest.indexOf(":");
    const prefix = colon > 0 ? rest.slice(0, colon) : "";
    const scopes = { src: "source", source: "source", repo: "repo", kind: "kind", state: "state" };
    const scope = scopes[prefix] || "text";
    const value = (scope === "text" ? rest : rest.slice(colon + 1)).trim().toLowerCase();
    return value ? { scope, value, negated } : null;
  }).filter(Boolean);
}

function termMatches(term, card) {
  const has = (text) => (text || "").toLowerCase().includes(term.value);
  if (term.scope === "source") return (card.source || "").toLowerCase().startsWith(term.value);
  if (term.scope === "repo") return has(card.repo);
  if (term.scope === "kind") return (card.kind || "").startsWith(term.value);
  if (term.scope === "state") {
    const state = card.state || "";
    return state.startsWith(term.value) || state.replace(/_/g, "").startsWith(term.value);
  }
  return has(card.title) || has(card.id) || has(card.repo);
}

function filterMatches(terms, card) {
  return terms.every((term) => termMatches(term, card) !== term.negated);
}

function shownOnBoard(card) {
  if (!onBoard(card)) return false;
  const terms = [...parseFilter(currentBoard()?.filter), ...parseFilter(ui.filter)];
  return filterMatches(terms, card);
}

function applyBoardColor() {
  const root = document.documentElement.style;
  const board = currentBoard();
  if (manyBoards() && board?.color) {
    root.setProperty("--accent", board.color);
    root.setProperty("--accent-deep", `color-mix(in srgb, ${board.color} 72%, #000000)`);
  } else {
    root.removeProperty("--accent");
    root.removeProperty("--accent-deep");
  }
}

function chooseBoard(key) {
  ui.board = key;
  ui.filter = "";
  ui.columnChosen = false;
  storeBoard(key);
  closeOverlay();
  render();
}

function boardSwitcher() {
  if (!manyBoards()) return null;
  const board = currentBoard();
  const waiting = boards().filter((b) => b.key !== board.key).reduce((sum, b) => sum + b.needs_you + b.approvals, 0);
  return h("button", { class: "board-switch", onclick: () => openOverlay("#boards") },
    h("span", { class: "board-dot", style: `background:${board.color}` }),
    h("span", {}, board.name),
    waiting ? h("span", { class: "board-waiting" }, waiting) : null,
    icon("chevron", 16, "down"));
}

function boardsDrawer() {
  const current = currentBoard();
  const rows = boards().map((board) => {
    const waiting = board.needs_you + board.approvals;
    const cap = board.cap ? ` of ${board.cap}` : "";
    const sub = `${board.cards} cards · ${board.live}${cap} running · ${AUTONOMY[board.autonomy]?.label || board.autonomy}`;
    return h("button", { class: `option${board.key === current?.key ? " on" : ""}`, onclick: () => chooseBoard(board.key) },
      h("span", { class: "opt-ic board-swatch", style: `background:${board.color}` }, board.name.charAt(0).toUpperCase()),
      h("span", { class: "grow" }, h("strong", {}, board.name), h("small", {}, sub)),
      waiting ? h("span", { class: "board-waiting" }, waiting) : null,
      h("span", { class: "radio" }));
  });
  return {
    title: "Boards",
    body: [
      h("h2", { class: "drawer-title" }, "Switch board"),
      h("p", { class: "hint" }, "Each board has its own repos, sources and autonomy. Add or edit boards in Settings on the Mac."),
      h("div", { style: "margin-top:16px" }, rows),
    ],
  };
}

function refreshLabel() {
  const refresh = currentBoard()?.refresh || ui.snap.refresh;
  if (refresh.running) return "Refreshing…";
  if (refresh.error) return "Last refresh failed";
  return refresh.last_at ? `Refreshed ${ago(refresh.last_at)}` : "Never refreshed";
}

function isTyping(container) {
  const focused = document.activeElement;
  return Boolean(focused && container.contains(focused) && (focused.tagName === "TEXTAREA" || focused.tagName === "INPUT"));
}

let toastTimer = null;
function toast(text, isError) {
  const el = $("toast");
  el.hidden = true;
  el.textContent = text;
  el.className = isError ? "error" : "";
  void el.offsetWidth;
  el.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { el.hidden = true; }, TOAST_MS);
}

async function act(path, body, button, options = {}) {
  if (button) button.disabled = true;
  try {
    const response = await fetch(path, {
      method: "POST",
      headers: { "Content-Type": "application/json", "X-Pushpak-Token": TOKEN },
      body: JSON.stringify(body || {}),
    });
    const data = await response.json().catch(() => ({}));
    if (!response.ok) {
      toast(data.error || `The Mac answered ${response.status}`, true);
      return false;
    }
    if (!options.quiet) toast(data.message || "Done");
    if (ui.overlay?.name === "card") loadDetail(ui.overlay.id);
    return true;
  } catch (err) {
    toast("Could not reach the Mac", true);
    return false;
  } finally {
    if (button) button.disabled = false;
  }
}

async function getJson(path) {
  const response = await fetch(path, { cache: "no-store" });
  if (!response.ok) throw new Error(`${response.status}`);
  return response.json();
}

function cardsIn(column) {
  return (ui.snap?.cards || []).filter((card) => card.column === column && onBoard(card));
}

function shownIn(column) {
  return (ui.snap?.cards || []).filter((card) => card.column === column && shownOnBoard(card));
}

function cardById(id) {
  return (ui.snap?.cards || []).find((card) => card.id === id);
}

function cardHash(id) {
  return `#card/${encodeURIComponent(id)}`;
}

function refresh(button) {
  return act("/api/refresh", { board: currentBoard()?.key || MAIN_BOARD }, button);
}

function thumb(card, extraClass = "") {
  const source = sourceOf(card?.source);
  const state = STATE_COLORS[card?.state] || "--muted";
  const showsState = card && card.state !== "inbox";
  return h("span", { class: `thumb ${extraClass}`.trim(), style: `${tone(source.color)};--state:var(${state})` },
    source.mark,
    showsState ? h("span", { class: "state-dot" }) : null);
}

function cardSubtitle(card) {
  const parts = [];
  if (card.drafting) parts.push("Drafting…");
  else parts.push(card.step || card.state_label);
  if (card.repo) parts.push(card.repo);
  if (card.own_autonomy) parts.push(AUTONOMY[card.autonomy]?.label);
  parts.push(`#${card.rank}`);
  return parts.filter(Boolean).join(" · ");
}

function cardItem(card) {
  return h("button", { class: "item", onclick: () => openOverlay(cardHash(card.id)) },
    thumb(card),
    h("span", { class: "item-main" },
      h("span", { class: "item-title" }, h("span", {}, card.title), card.unseen ? h("span", { class: "tag-new" }, "NEW") : null),
      h("span", { class: "item-sub" }, cardSubtitle(card))),
    icon("chevron", 18, "chev"));
}

function cardTile(card) {
  const source = sourceOf(card.source);
  return h("button", { class: "tile", onclick: () => openOverlay(cardHash(card.id)) },
    h("span", { class: "tile-art", style: tone(source.color) }, h("span", { class: "live" }, "LIVE"), source.mark),
    h("div", { class: "tile-title" }, card.title),
    h("div", { class: "tile-sub" }, card.step || card.repo || card.state_label));
}

function pageHead(title, options = {}) {
  return h("header", { class: "page-head" },
    h("div", { class: "titles" },
      options.eyebrow ? h("p", { class: "eyebrow" }, options.eyebrow) : null,
      h("h1", {}, options.brand ? h("img", { class: "brand-mark", src: "/logo.png", alt: "" }) : null, title),
      options.lede ? h("p", { class: "lede" }, options.lede) : null),
    options.trailing || null);
}

function section(title, body, action) {
  return h("section", { class: "section" },
    h("div", { class: "section-head" }, h("h2", {}, title), action || null),
    body);
}

function emptyState(iconName, title, text) {
  return h("div", { class: "empty" }, icon(iconName, 40), h("strong", {}, title), text ? h("p", {}, text) : null);
}

function refreshButton() {
  const running = (currentBoard()?.refresh || ui.snap.refresh).running;
  return h("button", { class: `round-btn${running ? " spin" : ""}`, "aria-label": "Refresh", disabled: running, onclick: (e) => refresh(e.currentTarget) }, icon("refresh", 20));
}

function avatarLetter() {
  const label = ui.snap?.account?.label || "P";
  return label.trim().charAt(0).toUpperCase();
}

function showColumn(key) {
  ui.column = key;
  ui.columnChosen = true;
  switchTab("board");
}

function statusChips() {
  const snap = ui.snap;
  const board = currentBoard();
  const autonomy = AUTONOMY[board?.autonomy || snap.autonomy] || AUTONOMY.ask;
  const refreshing = (board?.refresh || snap.refresh).running;
  const refreshTone = snap.refresh.error ? "--red" : "--muted";
  const workers = manyBoards() && board?.cap
    ? `${board.live}/${board.cap} here · ${snap.workers.live}/${snap.workers.max} Mac`
    : `${snap.workers.live}/${snap.workers.max} workers`;
  return h("div", { class: "chips" },
    h("button", { class: "chip", style: tone(autonomy.color), onclick: () => openOverlay("#autonomy") }, icon(autonomy.icon, 16), autonomy.label),
    h("span", { class: "chip", style: tone("--green") }, icon("terminal", 16), workers),
    h("button", { class: "chip", style: tone(refreshTone), disabled: refreshing, onclick: (e) => refresh(e.currentTarget) },
      icon("refresh", 16, refreshing ? "spin" : ""), refreshLabel()));
}

function approvalsBanner(count) {
  return h("button", { class: "banner", onclick: () => switchTab("inbox") },
    h("span", { class: "badge-ic" }, icon("bell", 22)),
    h("span", { class: "txt" },
      h("strong", {}, count === 1 ? "1 approval is waiting" : `${count} approvals are waiting`),
      h("small", {}, "Workers paused until you decide")),
    icon("chevron", 18));
}

function restartBanner(count) {
  const workers = count === 1 ? "1 worker" : `${count} workers`;
  return h("div", { class: "restart" },
    h("div", { class: "txt" },
      h("strong", {}, `${workers} stopped when the computer restarted`),
      h("small", {}, "Resume picks up each saved conversation. Workers over the limit wait in the queue.")),
    h("div", { class: "actions" },
      h("button", { class: "btn primary", onclick: (e) => act("/api/restart", { resume: true }, e.currentTarget) }, icon("play", 18), "Resume"),
      h("button", { class: "btn outline", onclick: (e) => act("/api/restart", { resume: false }, e.currentTarget) }, "Keep stopped")));
}

function homeView() {
  const snap = ui.snap;
  const needs = cardsIn("needs_you");
  const running = cardsIn("running");
  const todo = cardsIn("todo");
  const parts = [
    pageHead("Your work", {
      brand: true,
      eyebrow: manyBoards() ? boardSwitcher() : greeting(),
      trailing: h("button", { class: "avatar", "aria-label": "Account", onclick: () => switchTab("account") }, avatarLetter()),
    }),
    h("button", { class: "search-pill", onclick: () => openOverlay("#new") },
      h("span", { class: "txt" }, h("strong", {}, "Start a worker"), h("small", {}, "Describe a task in a few words")),
      h("span", { class: "go" }, icon("plus", 20))),
    statusChips(),
  ];
  if (snap.banner) parts.push(h("div", { class: "notice" }, icon("alert", 20), h("span", {}, snap.banner)));
  if (snap.interrupted) parts.push(restartBanner(snap.interrupted));
  if (snap.approvals.length) parts.push(approvalsBanner(snap.approvals.length));
  if (needs.length) parts.push(section("Needs you", h("div", { class: "list" }, needs.map(cardItem))));
  if (running.length) parts.push(section("Running now", h("div", { class: "carousel" }, running.map(cardTile))));
  if (todo.length) {
    const showAll = todo.length > UP_NEXT_COUNT ? h("button", { class: "link-btn", onclick: () => showColumn("todo") }, `Show all ${todo.length}`) : null;
    parts.push(section("Up next", h("div", { class: "list" }, todo.slice(0, UP_NEXT_COUNT).map(cardItem)), showAll));
  }
  if (!needs.length && !running.length && !todo.length && !snap.approvals.length) {
    parts.push(emptyState("sparkle", "Nothing waiting", "Pull down to refresh, or start a worker from an idea."));
  }
  return parts;
}

function pickDefaultColumn() {
  if (ui.columnChosen) return;
  if (shownIn("needs_you").length) ui.column = "needs_you";
  else if (shownIn("running").length) ui.column = "running";
  else ui.column = "todo";
}

function categoryBar() {
  return h("nav", { class: "categories", "aria-label": "Columns" }, COLUMNS.map((column) => {
    const cards = shownIn(column.key);
    const hot = cards.some((card) => card.unseen);
    return h("button", {
      class: `category${ui.column === column.key ? " on" : ""}`,
      onclick: () => { ui.column = column.key; ui.columnChosen = true; renderView(); window.scrollTo(0, 0); },
    },
    h("span", { class: "ic-wrap" }, icon(column.icon, 24), cards.length ? h("span", { class: `count${hot ? " hot" : ""}` }, cards.length) : null),
    column.title);
  }));
}

function setFilter(text) {
  ui.filter = text;
  ui.columnChosen = ui.columnChosen && Boolean(text);
  renderView();
}

function toggleSourceChip(source) {
  const token = `src:${source}`;
  const tokens = ui.filter.split(/\s+/).filter(Boolean);
  const next = tokens.includes(token) ? tokens.filter((t) => t !== token) : [...tokens.filter((t) => !t.startsWith("src:")), token];
  setFilter(next.join(" "));
}

function filterBar() {
  const input = h("input", {
    class: "filter-input",
    type: "search",
    placeholder: "Filter: words, src:, repo:, -word",
    value: ui.filter,
    autocapitalize: "off",
    autocomplete: "off",
    spellcheck: "false",
    oninput: (e) => { ui.filter = e.currentTarget.value; renderBoardList(); },
    onchange: (e) => setFilter(e.currentTarget.value),
  });
  const present = new Set((ui.snap?.cards || []).filter(onBoard).map((card) => card.source));
  const chips = SOURCE_CHIPS.filter((source) => present.has(source)).map((source) => {
    const on = ui.filter.split(/\s+/).includes(`src:${source}`);
    return h("button", { class: `chip${on ? " on" : ""}`, onclick: () => toggleSourceChip(source) }, sourceOf(source).name);
  });
  const saved = currentBoard()?.filter;
  return h("div", { class: "filter-bar" },
    h("div", { class: "filter-row" }, icon("search", 18), input,
      ui.filter ? h("button", { class: "link-btn", onclick: () => setFilter("") }, "Clear") : null),
    chips.length ? h("div", { class: "chips" }, chips) : null,
    saved ? h("p", { class: "hint" }, `Saved filter for this board: ${saved}`) : null);
}

function boardList() {
  const column = COLUMNS.find((c) => c.key === ui.column) || COLUMNS[0];
  const cards = shownIn(column.key);
  const hidden = cardsIn(column.key).length - cards.length;
  const note = hidden > 0 ? h("p", { class: "hint hidden-note" }, `${hidden} hidden by the filter`) : null;
  const body = cards.length
    ? h("div", { class: "list" }, cards.map(cardItem))
    : emptyState(column.icon, `Nothing in ${column.title}`, hidden ? "The filter hides every card here." : "Cards move here as workers change state.");
  return h("div", { id: "board-list" }, body, note);
}

function renderBoardList() {
  const list = $("board-list");
  if (!list) return;
  list.replaceWith(boardList());
  document.querySelector(".categories")?.replaceWith(categoryBar());
}

function boardView() {
  pickDefaultColumn();
  return [
    pageHead("Board", { eyebrow: boardSwitcher(), lede: refreshLabel(), trailing: refreshButton() }),
    filterBar(),
    categoryBar(),
    boardList(),
  ];
}

function approvalCard(approval) {
  const card = cardById(approval.card_id);
  const path = `/api/approvals/${encodeURIComponent(approval.id)}`;
  const noting = ui.denyNoteFor === approval.id;
  const decide = (body) => (e) => act(path, body, e.currentTarget);
  const startNote = () => {
    ui.denyNoteFor = approval.id;
    render();
    document.querySelector(".approval.noting textarea")?.focus();
  };
  const head = h("button", { class: "approval-head", onclick: () => openOverlay(cardHash(approval.card_id)) },
    thumb(card),
    h("span", { class: "item-main" },
      h("span", { class: "item-title" }, h("span", {}, approval.card_title)),
      approval.board_name ? h("span", { class: "board-tag", style: `--board:${boards().find((b) => b.key === approval.board)?.color || "var(--muted)"}` }, approval.board_name) : null,
      h("span", { class: "item-sub" }, `Wants to use ${shortTool(approval.tool)} · ${ago(approval.created_at)}`)),
    icon("chevron", 18, "chev"));
  const draft = h("details", {}, h("summary", {}, "Show the full draft"), h("pre", { class: "mono" }, approval.input));
  if (noting) {
    const note = h("textarea", { placeholder: "What should the worker change?", rows: 3 });
    const denyWithNote = async (e) => {
      if (await act(path, { allow: false, note: note.value }, e.currentTarget)) ui.denyNoteFor = null;
    };
    return h("article", { class: "approval noting", id: `approval-${approval.id}` },
      head, h("div", { class: "summary" }, approval.summary), draft, note,
      h("div", { class: "btn-row" },
        h("button", { class: "btn outline", onclick: () => { ui.denyNoteFor = null; render(); } }, "Back"),
        h("button", { class: "btn danger", onclick: denyWithNote }, "Deny with note")));
  }
  return h("article", { class: "approval", id: `approval-${approval.id}` },
    head, h("div", { class: "summary" }, approval.summary), draft,
    h("div", { class: "btn-row" },
      h("button", { class: "btn outline", onclick: decide({ allow: false }) }, "Deny"),
      h("button", { class: "btn primary", onclick: decide({ allow: true }) }, icon("check", 18), "Approve")),
    h("button", { class: "text-btn", onclick: startNote }, "Deny with a note"));
}

function inboxView() {
  const approvals = ui.snap.approvals;
  const lede = approvals.length ? `${approvals.length} waiting for your answer` : "Approvals from your workers land here";
  return [
    pageHead("Inbox", { lede }),
    approvals.length ? approvals.map(approvalCard) : emptyState("check", "You are all caught up", "No worker is waiting for you."),
  ];
}

function usageColor(pct, account) {
  if (!account.live) return "--muted";
  if (pct >= account.switch_at) return "--red";
  if (pct >= USAGE_WARN_PCT) return "--yellow";
  return "--green";
}

const AUTO_MODES = [
  { mode: "off", label: "Off", icon: "stop", color: "--muted", about: "Stay on the chosen account. You switch by hand." },
  { mode: "best", label: "Most room left", icon: "shield", color: "--green", about: "At the limit, move to the account with the most quota left." },
  { mode: "consume_first", label: "Use expiring quota first", icon: "bolt", color: "--orange", about: "Work on the account whose weekly limit resets soonest, so no quota goes to waste." },
  { mode: "next_available", label: "Next in line", icon: "refresh", color: "--blue", about: "At the limit, move to the next account by slot number, skipping full ones." },
];
const SWITCH_AT_PRESETS = [80, 90, 95, 98];
const MINUTE_MS = 60000;
const HOUR_MINUTES = 60;
const DAY_MINUTES = 1440;

function resetText(stamp) {
  if (!stamp) return "";
  const minutes = Math.round((new Date(stamp).getTime() - Date.now()) / MINUTE_MS);
  if (Number.isNaN(minutes)) return "";
  if (minutes <= 0) return "Reset";
  if (minutes < HOUR_MINUTES) return `Resets in ${minutes}m`;
  if (minutes < DAY_MINUTES) return `Resets in ${Math.floor(minutes / HOUR_MINUTES)}h ${minutes % HOUR_MINUTES}m`;
  return `Resets in ${Math.floor(minutes / DAY_MINUTES)}d ${Math.floor((minutes % DAY_MINUTES) / HOUR_MINUTES)}h`;
}

function meter(limit, account) {
  const pct = limit.pct;
  return h("div", { class: "meter", style: tone(usageColor(pct, account)) },
    h("div", { class: "meter-label" }, h("span", {}, limit.name), h("b", {}, `${Math.round(pct)}%`)),
    h("div", { class: "meter-track" }, h("div", { class: "meter-fill", style: `width:${Math.min(100, Math.max(0, pct))}%` })),
    limit.resets_at ? h("div", { class: "meter-reset" }, resetText(limit.resets_at)) : null);
}

function meters(limits, account) {
  return limits?.length ? h("div", { class: "meters" }, limits.map((limit) => meter(limit, account))) : null;
}

function profileCard(account) {
  if (!account) {
    return h("div", { class: "profile" }, h("span", { class: "avatar big" }, "P"),
      h("div", { class: "grow" }, h("strong", {}, "Pushpak"), h("small", {}, "No Claude account is chosen")));
  }
  return h("div", { class: "profile" },
    h("div", { class: "profile-top" },
      h("span", { class: "avatar big" }, avatarLetter()),
      h("div", { class: "grow" },
        h("strong", {}, account.label),
        account.label !== account.email ? h("small", {}, account.email) : null,
        account.live ? null : h("small", { class: "warn" }, account.status))),
    meters(account.limits, account));
}

function accountOption(choice, snap) {
  const chosen = snap.account?.email === choice.email;
  const meterInfo = { live: choice.live, switch_at: snap.auto_switch.switch_at };
  const seen = choice.live ? "Live" : `${choice.status}${choice.age_secs ? ` · last seen ${ago(new Date(Date.now() - choice.age_secs * 1000))}` : ""}`;
  const sub = [choice.label !== choice.email ? choice.email : null, choice.org, `Slot ${choice.number}`].filter(Boolean).join(" · ");
  return h("button", { class: `option account-option${chosen ? " on" : ""}`, onclick: (e) => act("/api/account", { email: choice.email }, e.currentTarget) },
    h("div", { class: "account-top" },
      h("span", { class: "grow" },
        h("strong", {}, choice.label),
        h("small", {}, sub),
        h("small", { class: choice.live ? "ok" : "warn" }, seen)),
      h("span", { class: "radio" })),
    meters(choice.limits, meterInfo) || h("small", { class: "hint" }, "No usage numbers yet"));
}

function autoSwitchGroup(snap) {
  const current = snap.auto_switch.on ? snap.auto_switch.strategy : "off";
  const save = (body) => (e) => act("/api/account/auto", body, e.currentTarget);
  const modes = AUTO_MODES.map((info) => h("button", {
    class: `option${current === info.mode ? " on" : ""}`,
    onclick: save({ mode: info.mode }),
  },
  h("span", { class: "opt-ic", style: tone(info.color) }, icon(info.icon, 22)),
  h("span", { class: "grow" }, h("strong", {}, info.label), h("small", {}, info.about)),
  h("span", { class: "radio" })));
  const on = current !== "off";
  const levels = h("div", { class: `switch-at${on ? "" : " off"}` },
    h("span", { class: "switch-at-label" }, "Switch when an account reaches"),
    h("div", { class: "chips" }, SWITCH_AT_PRESETS.map((pct) => h("button", {
      class: `chip${snap.auto_switch.switch_at === pct ? " on" : ""}`,
      disabled: !on,
      onclick: save({ mode: current, switch_at: pct }),
    }, `${pct}%`))));
  return group("Automatic switching", [...modes, levels]);
}

function settingRow(iconName, title, sub, onclick) {
  return h(onclick ? "button" : "div", { class: "setting", onclick },
    icon(iconName, 22),
    h("span", { class: "grow" }, h("strong", {}, title), sub ? h("small", {}, sub) : null),
    onclick ? icon("chevron", 18, "chev") : null);
}

function group(title, rows) {
  return h("section", { class: "group" }, h("h2", {}, title), rows);
}

function notificationRows() {
  if (!ui.snap.push) return [settingRow("bell", "Notifications are off", "Set web.push = true in the config on the Mac.")];
  const hint = isHomeScreenApp()
    ? "New approvals, cards that need you, finished workers and account switches."
    : "On iPhone this works only after Share, then Add to Home Screen.";
  return [
    settingRow("bell", "Turn on notifications", hint, (e) => turnOnNotifications(e.currentTarget)),
    settingRow("plane", "Send a test", "Checks that this phone gets them", (e) => act("/api/push/test", {}, e.currentTarget)),
  ];
}

function accountView() {
  const snap = ui.snap;
  const autonomy = AUTONOMY[snap.autonomy] || AUTONOMY.ask;
  const parts = [
    pageHead("Account"),
    profileCard(snap.account),
    group("Workers", [
      settingRow(autonomy.icon, "Autonomy", `${autonomy.label}. ${autonomy.about}`, () => openOverlay("#autonomy")),
      settingRow("terminal", "Running workers", `${snap.workers.live} of ${snap.workers.max} slots in use`),
      settingRow("refresh", "Refresh the board", refreshLabel(), snap.refresh.running ? undefined : (e) => refresh(e.currentTarget)),
    ]),
  ];
  if (snap.accounts.length) {
    parts.push(group("Claude account", snap.accounts.map((choice) => accountOption(choice, snap))));
    parts.push(autoSwitchGroup(snap));
  }
  parts.push(group("Notifications", notificationRows()));
  parts.push(h("p", { class: "foot" }, ui.offline ? "Pushpak · Mac offline" : "Pushpak · connected to your Mac"));
  return parts;
}

function renderView() {
  const view = $("view");
  if (isTyping(view)) return;
  const pull = h("div", { class: "pull", id: "pull" }, "Pull to refresh");
  if (!ui.snap) {
    view.replaceChildren(h("div", { class: "view" }, emptyState("refresh", "Connecting to the Mac…", "")));
    return;
  }
  const views = { home: homeView, board: boardView, inbox: inboxView, account: accountView };
  const build = views[ui.tab] || homeView;
  const sideScrolls = sideScrollPositions(view);
  view.replaceChildren(h("div", { class: "view" }, pull, build()));
  restoreSideScrolls(view, sideScrolls);
}

const SIDE_SCROLLERS = [".chips", ".carousel", ".categories"];

function sideScrollPositions(view) {
  return SIDE_SCROLLERS.map((selector) => view.querySelector(selector)?.scrollLeft || 0);
}

function restoreSideScrolls(view, positions) {
  SIDE_SCROLLERS.forEach((selector, index) => {
    const scroller = view.querySelector(selector);
    if (scroller) scroller.scrollLeft = positions[index];
  });
}

function renderTabbar() {
  const approvals = ui.snap?.approvals.length || 0;
  const unseen = (ui.snap?.cards || []).some((card) => card.unseen);
  $("tabbar").replaceChildren(...TABS.map((tab) => {
    const on = ui.tab === tab.key;
    return h("button", { class: `tab${on ? " on" : ""}`, "aria-current": on ? "page" : null, onclick: () => switchTab(tab.key) },
      icon(tab.icon, 24),
      h("span", {}, tab.title),
      tab.key === "inbox" && approvals ? h("span", { class: "badge" }, approvals) : null,
      tab.key === "board" && unseen ? h("span", { class: "dot" }) : null);
  }));
}

function cardActions(card) {
  const id = encodeURIComponent(card.id);
  const buttons = [];
  const canStart = ["inbox", "stopped", "failed"].includes(card.state) && !card.drafting;
  if (canStart) {
    buttons.push(h("button", { class: "btn primary block", onclick: (e) => act(`/api/cards/${id}/start`, {}, e.currentTarget) },
      icon("play", 18), card.state === "inbox" ? "Start worker" : "Restart worker"));
  }
  if (["running", "needs_you", "queued"].includes(card.state)) {
    buttons.push(h("button", { class: "btn danger block", onclick: (e) => act(`/api/cards/${id}/stop`, {}, e.currentTarget) }, icon("stop", 18), "Stop worker"));
  }
  if (!["running", "needs_you", "done"].includes(card.state)) {
    buttons.push(h("button", { class: "btn outline block", onclick: (e) => act(`/api/cards/${id}/close`, {}, e.currentTarget) }, icon("check", 18), "Close as done"));
  }
  return buttons.length ? h("div", { class: "actions" }, buttons) : null;
}

function block(title, ...body) {
  return h("section", { class: "block" }, h("h3", {}, title), body);
}

function detailBlocks(card, detail) {
  if (!detail) return [h("p", { class: "hint" }, "Loading the brief…")];
  const blocks = [];
  if (detail.outside_status) blocks.push(block("Outside status", h("div", { class: "summary" }, detail.outside_status)));
  if (detail.reason) blocks.push(block("Why it is here", h("p", {}, detail.reason)));
  blocks.push(block("Brief", h("details", {}, h("summary", {}, "Show the brief"), h("pre", { class: "mono" }, detail.brief))));
  if (detail.events.length) {
    blocks.push(block("Activity", detail.events.map((event) => h("div", { class: "event" },
      h("span", { class: "when" }, clock(event.at)),
      h("span", { class: "body" }, h("span", { class: "kind" }, event.kind), h("span", { class: "text" }, event.text))))));
  }
  return blocks;
}

const CHAT_WIDE_PX = 900;
const CHAT_INFO_WIDE_PX = 1240;
const COLLAPSE_CHARS = 1800;
const PENDING_FORGET_MS = 120000;
const PENDING_MATCH_SLACK_MS = 5000;
const PEEK_LINES = 14;
const STICK_TO_BOTTOM_PX = 80;
const COMPOSER_MAX_PX = 220;
const QUICK_REPLIES = ["Yes", "No", "Go on", "1", "2", "3"];
const LIVE_STATES = ["running", "needs_you", "queued"];
const SESSION_ORDER = ["needs_you", "running", "queued", "review", "stopped", "failed", "inbox", "done"];
const TOOL_ICONS = { Bash: "terminal", Read: "eye", Grep: "search", Glob: "search", WebSearch: "search", ToolSearch: "search", Skill: "sparkle", Agent: "bolt", Task: "bolt" };
const URL_PATTERN = /^https?:\/\/[^\s<>()]+[^\s<>().,;:!?'"]/;
const INLINE_PATTERN = /(`[^`\n]+`)|(\*\*[^*\n]+\*\*)|(\[[^\]\n]+\]\(https?:\/\/[^)\s]+\))|(https?:\/\/[^\s<>()]+[^\s<>().,;:!?'"])/g;

const chat = {
  id: null,
  total: 0,
  messages: [],
  loaded: false,
  mode: "chat",
  infoOpen: window.innerWidth >= CHAT_INFO_WIDE_PX,
  openTools: new Set(),
  openLong: new Set(),
  pending: [],
  drafts: {},
};

function isWide() {
  return window.innerWidth >= CHAT_WIDE_PX;
}

function sendsOnEnter() {
  return !window.matchMedia("(pointer: coarse)").matches;
}

function squash(text) {
  return String(text || "").replace(/\s+/g, " ").trim();
}

function dayLabel(stamp) {
  const at = new Date(stamp);
  if (Number.isNaN(at.getTime())) return "";
  const today = new Date();
  const yesterday = new Date(today.getTime() - 86400000);
  if (at.toDateString() === today.toDateString()) return "Today";
  if (at.toDateString() === yesterday.toDateString()) return "Yesterday";
  return at.toLocaleDateString([], { weekday: "short", month: "short", day: "numeric" });
}

function inlineMarkdown(text) {
  const nodes = [];
  let last = 0;
  for (const match of text.matchAll(INLINE_PATTERN)) {
    if (match.index > last) nodes.push(text.slice(last, match.index));
    const [whole, code, bold, link, bare] = match;
    if (code) nodes.push(h("code", {}, code.slice(1, -1)));
    else if (bold) nodes.push(h("strong", {}, bold.slice(2, -2)));
    else if (link) {
      const label = link.slice(1, link.indexOf("]("));
      const href = link.slice(link.indexOf("](") + 2, -1);
      nodes.push(h("a", { href, target: "_blank", rel: "noopener noreferrer" }, label));
    } else if (bare && URL_PATTERN.test(bare)) nodes.push(h("a", { href: bare, target: "_blank", rel: "noopener noreferrer" }, bare));
    else nodes.push(whole);
    last = match.index + whole.length;
  }
  if (last < text.length) nodes.push(text.slice(last));
  return nodes;
}

function copyButton(text) {
  return h("button", {
    class: "copy",
    onclick: async (e) => {
      const button = e.currentTarget;
      try {
        await navigator.clipboard.writeText(text);
        button.textContent = "Copied";
      } catch {
        button.textContent = "Could not copy";
      }
      setTimeout(() => { button.textContent = "Copy"; }, 1500);
    },
  }, "Copy");
}

function codeBlock(code, language) {
  return h("div", { class: "code" },
    h("div", { class: "code-bar" }, h("span", {}, language || "text"), copyButton(code)),
    h("pre", {}, code));
}

const BLOCK_STARTS = [/^```/, /^#{1,6}\s/, /^\s*[-*+]\s+/, /^\s*\d+[.)]\s+/, /^>\s?/, /^\s*\|.*\|\s*$/];

function startsBlock(line) {
  return BLOCK_STARTS.some((pattern) => pattern.test(line));
}

function tableCells(line) {
  return line.trim().replace(/^\|/, "").replace(/\|$/, "").split("|").map((cell) => cell.trim());
}

function listItems(lines, start, pattern) {
  const items = [];
  let at = start;
  while (at < lines.length && (pattern.test(lines[at]) || (items.length && /^\s{2,}\S/.test(lines[at])))) {
    const line = lines[at];
    if (pattern.test(line)) {
      const depth = Math.min(3, Math.floor(line.match(/^\s*/)[0].length / 2));
      items.push({ depth, text: line.replace(pattern, "") });
    } else items[items.length - 1].text += ` ${line.trim()}`;
    at += 1;
  }
  return { items, next: at };
}

function markdown(text) {
  const lines = text.split("\n");
  const out = [];
  let at = 0;
  while (at < lines.length) {
    const line = lines[at];
    const trimmed = line.trim();
    if (!trimmed) { at += 1; continue; }
    if (trimmed.startsWith("```")) {
      const language = trimmed.slice(3).trim();
      const code = [];
      at += 1;
      while (at < lines.length && !lines[at].trim().startsWith("```")) code.push(lines[at++]);
      out.push(codeBlock(code.join("\n"), language));
      at += 1;
      continue;
    }
    const heading = trimmed.match(/^(#{1,6})\s+(.*)$/);
    if (heading) {
      out.push(h("p", { class: `md-h md-h${Math.min(3, heading[1].length)}` }, inlineMarkdown(heading[2])));
      at += 1;
      continue;
    }
    if (/^(-{3,}|\*{3,}|_{3,})$/.test(trimmed)) { out.push(h("hr", {})); at += 1; continue; }
    if (/^\s*\|.*\|\s*$/.test(line) && /^\s*\|?\s*:?-{2,}/.test(lines[at + 1] || "")) {
      const head = tableCells(line);
      const rows = [];
      at += 2;
      while (at < lines.length && /^\s*\|.*\|\s*$/.test(lines[at])) rows.push(tableCells(lines[at++]));
      out.push(h("div", { class: "table-wrap" }, h("table", {},
        h("thead", {}, h("tr", {}, head.map((cell) => h("th", {}, inlineMarkdown(cell))))),
        h("tbody", {}, rows.map((row) => h("tr", {}, row.map((cell) => h("td", {}, inlineMarkdown(cell)))))))));
      continue;
    }
    const bulleted = /^\s*[-*+]\s+/;
    const numbered = /^\s*\d+[.)]\s+/;
    if (bulleted.test(line) || numbered.test(line)) {
      const ordered = numbered.test(line);
      const { items, next } = listItems(lines, at, ordered ? numbered : bulleted);
      const first = ordered ? Number(trimmed.match(/^\d+/)[0]) : null;
      out.push(h(ordered ? "ol" : "ul", { start: ordered && first !== 1 ? first : null },
        items.map((item) => h("li", { class: item.depth ? `depth-${item.depth}` : null }, inlineMarkdown(item.text)))));
      at = next;
      continue;
    }
    if (/^>\s?/.test(line)) {
      const quoted = [];
      while (at < lines.length && /^>\s?/.test(lines[at])) quoted.push(lines[at++].replace(/^>\s?/, ""));
      out.push(h("blockquote", {}, inlineMarkdown(quoted.join(" "))));
      continue;
    }
    const paragraph = [line];
    at += 1;
    while (at < lines.length && lines[at].trim() && !startsBlock(lines[at])) paragraph.push(lines[at++]);
    out.push(h("p", {}, paragraph.flatMap((part, index) => (index ? [h("br", {}), ...inlineMarkdown(part)] : inlineMarkdown(part)))));
  }
  return out;
}

function chatCard() {
  return chat.id ? cardById(chat.id) : null;
}

function hasLiveWorker(card) {
  return Boolean(card?.has_worker && LIVE_STATES.includes(card.state));
}

function sessionCards() {
  const cards = (ui.snap?.cards || []).filter((card) => card.has_worker || card.id === chat.id || ["needs_you", "running", "review"].includes(card.state));
  const order = (card) => {
    const index = SESSION_ORDER.indexOf(card.state);
    return index === -1 ? SESSION_ORDER.length : index;
  };
  return cards.sort((a, b) => order(a) - order(b) || a.rank - b.rank);
}

function sessionRow(card) {
  const on = card.id === chat.id;
  return h("button", {
    class: `session${on ? " on" : ""}`,
    "aria-current": on ? "true" : null,
    onclick: () => { if (!on) location.replace(cardHash(card.id)); },
  },
  thumb(card),
  h("span", { class: "item-main" },
    h("span", { class: "item-title" }, h("span", {}, card.title), card.unseen ? h("span", { class: "unseen-dot" }) : null),
    h("span", { class: "item-sub" }, card.drafting ? "Drafting…" : card.step || card.state_label)));
}

function renderChatSidebar() {
  const list = sessionCards();
  $("chat-sessions").replaceChildren(
    h("div", { class: "chat-side-head" },
      h("button", { class: "round-btn ghost", "aria-label": "Back to the board", onclick: closeOverlay }, icon("close", 20)),
      h("h2", {}, "Sessions"),
      h("button", { class: "round-btn ghost", "aria-label": "New card", onclick: () => location.replace("#new") }, icon("plus", 20))),
    h("div", { class: "chat-side-list" }, list.length ? list.map(sessionRow) : h("p", { class: "hint" }, "No sessions yet.")));
}

function modeButton(mode, label, iconName) {
  const on = chat.mode === mode;
  return h("button", { class: `seg${on ? " on" : ""}`, "aria-pressed": on ? "true" : "false", onclick: () => setChatMode(mode) }, icon(iconName, 16), h("span", {}, label));
}

function renderChatHead(card) {
  const color = STATE_COLORS[card.state] || "--muted";
  const status = card.drafting ? "Drafting the prompt…" : [card.state_label, card.step].filter(Boolean).join(" · ");
  $("chat-head").replaceChildren(
    h("button", { class: "round-btn ghost back", "aria-label": "Back", onclick: closeOverlay }, icon("chevron", 22, "flip")),
    thumb(card),
    h("div", { class: "chat-title" },
      h("strong", {}, card.title),
      h("span", { class: "chat-status", style: tone(color) }, h("span", { class: `pulse-dot${card.state === "running" ? " live-dot" : ""}` }), status)),
    card.has_worker ? h("div", { class: "segs", role: "group", "aria-label": "View" }, modeButton("chat", "Chat", "list"), modeButton("screen", "Screen", "terminal")) : null,
    h("button", { class: `round-btn ghost${chat.infoOpen ? " on" : ""}`, "aria-label": "Card details", "aria-pressed": chat.infoOpen ? "true" : "false", onclick: toggleInfo }, icon("panel", 20)));
}

function setChatMode(mode) {
  chat.mode = mode;
  renderChat();
  if (mode === "screen") {
    const box = $("chat-screen");
    if (box) box.scrollTop = box.scrollHeight;
  } else scrollChatToBottom();
}

function toggleInfo() {
  chat.infoOpen = !chat.infoOpen;
  renderChat();
}

function toolGroup(tools, key) {
  const open = chat.openTools.has(key);
  const names = [...new Set(tools.map((tool) => tool.tool))];
  const failed = tools.filter((tool) => tool.failed).length;
  const last = tools[tools.length - 1];
  const toggle = () => {
    if (open) chat.openTools.delete(key); else chat.openTools.add(key);
    renderMessages(false);
  };
  return h("div", { class: `tools${open ? " open" : ""}` },
    h("button", { class: "tools-head", "aria-expanded": open ? "true" : "false", onclick: toggle },
      icon(TOOL_ICONS[last.tool] || "bolt", 15),
      h("span", { class: "tools-count" }, tools.length === 1 ? last.tool : `${tools.length} steps`),
      h("span", { class: "tools-sum" }, open ? names.join(", ") : last.text || names.join(", ")),
      failed ? h("span", { class: "tools-failed" }, `${failed} failed`) : null,
      icon("chevron", 15, "chev")),
    open ? h("ol", { class: "tools-list" }, tools.map((tool) => h("li", { class: tool.failed ? "failed" : null },
      h("span", { class: "tool-name" }, tool.tool),
      h("span", { class: "tool-text" }, tool.text)))) : null);
}

function bubble(message, key, isLastOfRun) {
  const mine = message.speaker === "you";
  const long = !mine && message.text.length > COLLAPSE_CHARS;
  const expanded = chat.openLong.has(key);
  const body = mine ? h("div", { class: "plain" }, message.text) : h("div", { class: "md" }, markdown(message.text));
  const toggleLong = () => {
    if (expanded) chat.openLong.delete(key); else chat.openLong.add(key);
    renderMessages(false);
  };
  return h("div", { class: `row ${mine ? "mine" : "theirs"}${isLastOfRun ? " tail" : ""}` },
    !mine ? h("span", { class: "who" }, isLastOfRun ? h("img", { src: "/logo.png", alt: "" }) : null) : null,
    h("div", { class: `bubble${long && !expanded ? " clipped" : ""}${message.pending ? ` pending ${message.pending}` : ""}` },
      body,
      long ? h("button", { class: "more", onclick: toggleLong }, expanded ? "Show less" : "Show more") : null,
      isLastOfRun ? h("span", { class: "time" }, message.pending === "sending" ? "Sending…" : message.pending === "failed" ? "Not sent" : clock(message.at)) : null));
}

function chatTimeline() {
  const base = chat.total - chat.messages.length;
  const entries = chat.messages.map((message, index) => ({ ...message, key: `m${base + index}` }));
  for (const sent of chat.pending) entries.push({ speaker: "you", text: sent.text, at: new Date(sent.at).toISOString(), pending: sent.state, key: `p${sent.at}` });
  return entries;
}

function messageNodes(entries) {
  const nodes = [];
  let lastDay = "";
  for (let index = 0; index < entries.length; index += 1) {
    const entry = entries[index];
    const day = entry.at ? dayLabel(entry.at) : "";
    if (day && day !== lastDay) {
      nodes.push(h("div", { class: "day" }, h("span", {}, day)));
      lastDay = day;
    }
    if (entry.speaker === "tool") {
      const run = [entry];
      while (entries[index + 1]?.speaker === "tool") run.push(entries[++index]);
      nodes.push(toolGroup(run, entry.key));
      continue;
    }
    if (entry.speaker === "notice") {
      nodes.push(h("div", { class: "notice" }, h("span", {}, entry.text)));
      continue;
    }
    const next = entries[index + 1];
    const endsRun = !next || next.speaker !== entry.speaker;
    nodes.push(bubble(entry, entry.key, endsRun));
  }
  return nodes;
}

function screenPeek() {
  const lines = (ui.screen || "").split("\n");
  const tail = lines.slice(-PEEK_LINES).join("\n").trim();
  return tail;
}

function liveFooter(card) {
  if (card.state === "running") {
    return h("div", { class: "row theirs tail typing-row" },
      h("span", { class: "who" }, h("img", { src: "/logo.png", alt: "" })),
      h("div", { class: "bubble typing" }, h("span", { class: "dots" }, h("i"), h("i"), h("i")), card.step ? h("span", { class: "typing-step" }, card.step) : null));
  }
  if (card.state === "needs_you" && card.has_worker) {
    const peek = screenPeek();
    return h("div", { class: "waiting" },
      h("div", { class: "waiting-head" }, icon("alert", 18), h("strong", {}, "The worker is waiting for you"),
        h("button", { class: "text-link", onclick: () => setChatMode("screen") }, "Open screen")),
      peek ? h("pre", { class: "peek" }, peek) : h("p", { class: "hint" }, "Reading the screen…"));
  }
  return null;
}

function emptyChat(card) {
  if (!chat.loaded) return h("div", { class: "chat-empty" }, h("span", { class: "dots" }, h("i"), h("i"), h("i")), h("p", {}, "Loading the conversation…"));
  const text = card.has_worker ? "The worker has not written anything yet." : "No worker has run on this card yet. Start one to begin the conversation.";
  return h("div", { class: "chat-empty" }, icon("sparkle", 36), h("p", {}, text));
}

function isNearBottom(box) {
  return box.scrollHeight - box.scrollTop - box.clientHeight < STICK_TO_BOTTOM_PX;
}

function scrollChatToBottom() {
  const box = $("chat-scroll");
  if (box) box.scrollTop = box.scrollHeight;
  $("chat-jump").hidden = true;
}

function renderMessages(stickIfNear) {
  const card = chatCard();
  const box = $("chat-scroll");
  if (!card || !box) return;
  const near = isNearBottom(box);
  const before = box.scrollTop;
  const grew = chat.renderedTotal !== undefined && chat.total > chat.renderedTotal;
  const entries = chatTimeline();
  const inner = h("div", { class: "chat-inner" },
    chat.total > chat.messages.length ? h("div", { class: "notice" }, h("span", {}, "Older messages are hidden")) : null,
    entries.length ? messageNodes(entries) : emptyChat(card),
    liveFooter(card));
  box.replaceChildren(inner);
  chat.renderedTotal = chat.total;
  if (stickIfNear && near) scrollChatToBottom();
  else {
    box.scrollTop = before;
    if (grew && !near) $("chat-jump").hidden = false;
  }
}

function renderScreen() {
  const box = $("chat-screen");
  if (!box) return;
  const atBottom = isNearBottom(box);
  box.textContent = ui.screen || "Waiting for the screen…";
  if (atBottom) box.scrollTop = box.scrollHeight;
}

function infoBody(card) {
  const detail = ui.detail && ui.detail.id === card.id ? ui.detail : null;
  const source = sourceOf(card.source);
  const facts = [source.name, card.kind, card.repo, `Rank #${card.rank}`].filter(Boolean).join(" · ");
  const parts = [
    h("div", { class: "hero" }, thumb(card, "big"),
      h("div", {}, h("span", { class: "status-pill", style: tone(STATE_COLORS[card.state] || "--muted") }, card.state_label),
        card.own_autonomy ? h("p", { class: "facts" }, `${AUTONOMY[card.autonomy]?.label || card.autonomy} for this card`) : null)),
    h("h2", { class: "hero-title" }, card.title),
    h("p", { class: "facts" }, facts),
    cardActions(card),
    ...detailBlocks(card, detail),
  ];
  if (card.url) {
    parts.push(h("section", { class: "block" }, h("a", { class: "row-link", href: card.url, target: "_blank", rel: "noopener noreferrer" },
      icon("external", 22), h("span", { class: "grow" }, h("strong", {}, `Open in ${source.name}`), h("small", {}, card.url)), icon("chevron", 18))));
  }
  return parts;
}

function renderChatInfo(card) {
  const info = $("chat-info");
  info.hidden = !chat.infoOpen;
  if (!chat.infoOpen || isTyping(info)) return;
  const scroll = info.querySelector(".chat-info-body")?.scrollTop || 0;
  const body = h("div", { class: "chat-info-body" }, infoBody(card));
  info.replaceChildren(
    h("div", { class: "chat-info-head" }, h("h2", {}, "Details"), h("button", { class: "round-btn ghost", "aria-label": "Close details", onclick: toggleInfo }, icon("close", 20))),
    body);
  body.scrollTop = scroll;
}

function renderTray(card) {
  const tray = $("chat-tray");
  if (isTyping(tray)) return;
  const approvals = ui.snap.approvals.filter((approval) => approval.card_id === card.id);
  const label = approvals.length === 1 ? "The worker asks for your approval" : `The worker asks for ${approvals.length} approvals`;
  tray.replaceChildren(h("div", { class: "tray-label" }, icon("shield", 16), label), ...approvals.map(approvalCard));
  tray.hidden = !approvals.length;
}

function renderComposer(card) {
  const live = hasLiveWorker(card);
  const composer = $("chat-composer");
  composer.classList.toggle("off", !live);
  const input = $("chat-input");
  input.disabled = !live;
  input.placeholder = live ? "Message the worker" : "No worker is running";
  input.title = live && sendsOnEnter() ? "Enter sends. Shift+Enter adds a new line." : "";
  $("chat-quick").hidden = !(live && card.state === "needs_you");
  const canStart = ["inbox", "stopped", "failed", "review"].includes(card.state) && !card.drafting && !live;
  const start = $("chat-start");
  start.hidden = !canStart;
  start.textContent = card.state === "inbox" ? "Start worker" : "Restart worker";
  updateSendButton();
}

function updateSendButton() {
  const input = $("chat-input");
  $("chat-send").disabled = input.disabled || !input.value.trim();
}

function autosize() {
  const input = $("chat-input");
  input.style.height = "auto";
  input.style.height = `${Math.min(input.scrollHeight, COMPOSER_MAX_PX)}px`;
}

async function sendChat(text) {
  const card = chatCard();
  const message = (text ?? $("chat-input").value).trim();
  if (!card || !message || !hasLiveWorker(card)) return;
  const sent = { text: message, at: Date.now(), state: "sending" };
  chat.pending.push(sent);
  if (text === undefined) {
    $("chat-input").value = "";
    chat.drafts[card.id] = "";
    autosize();
    updateSendButton();
  }
  renderMessages(false);
  scrollChatToBottom();
  const ok = await act(`/api/cards/${encodeURIComponent(card.id)}/reply`, { text: message }, null, { quiet: true });
  sent.state = ok ? "sent" : "failed";
  if (!ok && text === undefined && !$("chat-input").value) {
    $("chat-input").value = message;
    autosize();
    updateSendButton();
  }
  renderMessages(true);
}

function settlePending() {
  const now = Date.now();
  const yours = chat.messages.filter((message) => message.speaker === "you");
  chat.pending = chat.pending.filter((sent) => {
    if (now - sent.at > PENDING_FORGET_MS) return false;
    if (sent.state === "failed") return true;
    const arrived = yours.some((message) => squash(message.text) === squash(sent.text) && new Date(message.at).getTime() >= sent.at - PENDING_MATCH_SLACK_MS);
    return !arrived;
  });
}

function buildChatShell() {
  const input = h("textarea", { id: "chat-input", rows: 1, enterkeyhint: "send", autocomplete: "off", "aria-label": "Message" });
  input.addEventListener("input", () => {
    chat.drafts[chat.id] = input.value;
    autosize();
    updateSendButton();
  });
  input.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !e.shiftKey && !e.isComposing && sendsOnEnter()) {
      e.preventDefault();
      sendChat();
    }
  });
  const scroll = h("div", { id: "chat-scroll", class: "chat-scroll" });
  scroll.addEventListener("scroll", () => { if (isNearBottom(scroll)) $("chat-jump").hidden = true; }, { passive: true });
  const startWorker = (e) => act(`/api/cards/${encodeURIComponent(chat.id)}/start`, {}, e.currentTarget);
  $("chat").replaceChildren(
    h("aside", { id: "chat-sessions", class: "chat-sessions" }),
    h("div", { class: "chat-main" },
      h("header", { id: "chat-head", class: "chat-head" }),
      h("div", { class: "chat-stage" },
        scroll,
        h("pre", { id: "chat-screen", class: "chat-screen terminal", hidden: true }),
        h("button", { id: "chat-jump", class: "jump", hidden: true, onclick: scrollChatToBottom }, icon("chevron", 16, "down"), "New messages")),
      h("footer", { id: "chat-composer", class: "composer" },
        h("div", { id: "chat-tray", class: "tray", hidden: true }),
        h("div", { id: "chat-quick", class: "quick", hidden: true },
          QUICK_REPLIES.map((reply) => h("button", { class: "chip", onclick: () => sendChat(reply) }, reply))),
        h("div", { class: "compose-row" },
          h("button", { id: "chat-start", class: "btn primary start", hidden: true, onclick: startWorker }, "Start worker"),
          h("div", { class: "compose-box" }, input,
            h("button", { id: "chat-send", class: "send", "aria-label": "Send", disabled: true, onclick: () => sendChat() }, icon("arrow", 18, "up")))))),
    h("aside", { id: "chat-info", class: "chat-info", hidden: true }));
}

function openChat(id) {
  const fresh = chat.id !== id;
  if (fresh) {
    chat.id = id;
    chat.total = 0;
    chat.messages = [];
    chat.loaded = false;
    chat.pending = [];
    chat.openTools = new Set();
    chat.openLong = new Set();
    chat.renderedTotal = undefined;
    chat.mode = "chat";
    buildChatShell();
    $("chat-input").value = chat.drafts[id] || "";
    loadChat(id);
  }
  $("chat").hidden = false;
  document.body.classList.add("chat-open");
  renderChat();
  if (fresh) {
    scrollChatToBottom();
    autosize();
    if (sendsOnEnter()) $("chat-input").focus({ preventScroll: true });
  }
}

function closeChat() {
  if ($("chat").hidden) return;
  $("chat").hidden = true;
  document.body.classList.remove("chat-open");
  chat.id = null;
}

function renderChat() {
  if (!chat.id || !ui.snap) return;
  const card = chatCard();
  if (!card) {
    $("chat-head").replaceChildren(
      h("button", { class: "round-btn ghost back", "aria-label": "Back", onclick: closeOverlay }, icon("chevron", 22, "flip")),
      h("div", { class: "chat-title" }, h("strong", {}, "This card is gone")));
    $("chat-scroll").replaceChildren(emptyState("alert", "This card is gone", "It is no longer on the board."));
    return;
  }
  const page = $("chat");
  page.classList.toggle("wide", isWide());
  page.classList.toggle("with-info", chat.infoOpen);
  const showScreen = chat.mode === "screen" && card.has_worker;
  $("chat-scroll").hidden = showScreen;
  $("chat-screen").hidden = !showScreen;
  if (showScreen) $("chat-jump").hidden = true;
  if (isWide()) renderChatSidebar();
  renderChatHead(card);
  renderMessages(true);
  if (showScreen) renderScreen();
  renderTray(card);
  renderComposer(card);
  renderChatInfo(card);
}

function takeChat(data) {
  if (data.id !== chat.id) return;
  chat.total = data.total;
  chat.messages = data.messages;
  chat.loaded = true;
  settlePending();
  renderMessages(true);
}

async function loadChat(id) {
  try {
    takeChat(await getJson(`/api/cards/${encodeURIComponent(id)}/chat`));
  } catch {
    if (chat.id === id) {
      chat.loaded = true;
      renderMessages(true);
    }
  }
}

function newDrawer() {
  const idea = h("textarea", { class: "idea", placeholder: "What should a worker do? A rough idea is enough.", rows: 7 });
  const submit = async (start, button) => {
    if (!idea.value.trim()) { toast("Write the idea first", true); return; }
    if (await act("/api/cards", { idea: idea.value, start, board: currentBoard()?.key || MAIN_BOARD }, button)) closeOverlay();
  };
  setTimeout(() => idea.focus(), DRAWER_ANIMATION_MS);
  return {
    title: "New card",
    tall: true,
    body: [
      h("h2", { class: "drawer-title" }, "What needs doing?"),
      h("p", { class: "hint" }, manyBoards()
        ? `Pushpak turns your idea into a full prompt before the worker starts. The card goes on ${currentBoard().name}.`
        : "Pushpak turns your idea into a full prompt before the worker starts."),
      idea,
      h("div", { class: "btn-row" },
        h("button", { class: "btn outline", onclick: (e) => submit(false, e.currentTarget) }, "Save to To do"),
        h("button", { class: "btn primary", onclick: (e) => submit(true, e.currentTarget) }, icon("play", 18), "Start now")),
    ],
  };
}

function autonomyDrawer() {
  const board = currentBoard();
  const active = board?.autonomy || ui.snap.autonomy;
  const options = Object.entries(AUTONOMY).map(([mode, info]) => h("button", {
    class: `option${active === mode ? " on" : ""}`,
    onclick: async (e) => { if (await act("/api/autonomy", { mode, board: board?.key || MAIN_BOARD }, e.currentTarget)) closeOverlay(); },
  },
  h("span", { class: "opt-ic", style: tone(info.color) }, icon(info.icon, 22)),
  h("span", { class: "grow" }, h("strong", {}, info.label), h("small", {}, info.about)),
  h("span", { class: "radio" })));
  return {
    title: "Autonomy",
    body: [
      h("h2", { class: "drawer-title" }, "How much can workers do alone?"),
      h("p", { class: "hint" }, manyBoards()
        ? `This sets the mode for every card on ${board.name} that has no mode of its own.`
        : "This sets the mode for every card that has no mode of its own."),
      h("div", { style: "margin-top:16px" }, options),
    ],
  };
}

function drawerContent(overlay) {
  if (overlay.name === "new") return newDrawer();
  if (overlay.name === "boards") return boardsDrawer();
  return autonomyDrawer();
}

let drawerHideTimer = null;

function showDrawer() {
  clearTimeout(drawerHideTimer);
  if (document.body.classList.contains("drawer-open")) return;
  const drawer = $("drawer");
  drawer.hidden = false;
  $("scrim").hidden = false;
  drawer.style.transform = "";
  void drawer.offsetHeight;
  document.body.classList.add("drawer-open");
}

function hideDrawer() {
  const drawer = $("drawer");
  if (drawer.hidden) return;
  drawer.style.transform = "";
  document.body.classList.remove("drawer-open");
  clearTimeout(drawerHideTimer);
  drawerHideTimer = setTimeout(() => {
    drawer.hidden = true;
    $("scrim").hidden = true;
    $("drawer-body").replaceChildren();
  }, DRAWER_ANIMATION_MS);
}

function renderDrawer(fresh) {
  const overlay = ui.overlay;
  if (overlay?.name === "card" && ui.snap) {
    hideDrawer();
    openChat(overlay.id);
    return;
  }
  closeChat();
  if (!overlay || (!ui.snap && overlay.name !== "new")) {
    hideDrawer();
    return;
  }
  const drawer = $("drawer");
  const body = $("drawer-body");
  const opening = fresh || !document.body.classList.contains("drawer-open");
  if (!opening && (overlay.name === "new" || isTyping(drawer))) return;
  const scroll = body.scrollTop;
  const content = drawerContent(overlay);
  $("drawer-bar").replaceChildren(
    h("button", { class: "round-btn", "aria-label": "Close", onclick: closeOverlay }, icon("close", 20)),
    h("h2", {}, content.title),
    h("span", { class: "spacer" }));
  body.replaceChildren(...content.body.flat().filter(Boolean));
  drawer.classList.toggle("tall", Boolean(content.tall));
  body.scrollTop = opening ? 0 : scroll;
  showDrawer();
}

function render(fresh) {
  applyBoardColor();
  document.body.classList.toggle("offline", ui.offline);
  $("offline").hidden = !ui.offline;
  renderTabbar();
  renderView();
  renderDrawer(Boolean(fresh));
}

function parseHash() {
  const hash = decodeURIComponent(location.hash.slice(1));
  if (hash.startsWith("card/")) return { overlay: { name: "card", id: hash.slice(5) } };
  if (hash.startsWith("approval/")) return { tab: "inbox", focus: hash.slice(9) };
  if (hash === "approvals") return { tab: "inbox" };
  if (hash === "settings") return { tab: "account" };
  if (hash === "new" || hash === "autonomy" || hash === "boards") return { overlay: { name: hash } };
  if (TABS.some((tab) => tab.key === hash)) return { tab: hash };
  return { tab: "home" };
}

function switchTab(key) {
  if (ui.tab === key && !ui.overlay) {
    window.scrollTo({ top: 0, behavior: "smooth" });
    return;
  }
  location.replace(`#${key}`);
}

function openOverlay(hash) {
  if (location.hash === hash) { onRoute(); return; }
  ui.overlayPushed = true;
  location.hash = hash;
}

function closeOverlay() {
  if (!ui.overlay) return;
  if (ui.overlayPushed) history.back();
  else location.replace(`#${ui.tab}`);
}

function onRoute() {
  const route = parseHash();
  const tabChanged = Boolean(route.tab) && route.tab !== ui.tab;
  if (tabChanged && isTyping($("view"))) document.activeElement.blur();
  if (route.tab) ui.tab = route.tab;
  const before = ui.overlay;
  ui.overlay = route.overlay || null;
  if (!ui.overlay) ui.overlayPushed = false;
  ui.denyNoteFor = null;
  const watch = ui.overlay?.name === "card" ? ui.overlay.id : null;
  if (watch !== ui.watching) {
    ui.watching = watch;
    ui.screen = "";
    connect();
  }
  const overlayChanged = JSON.stringify(before) !== JSON.stringify(ui.overlay);
  render(overlayChanged);
  if (tabChanged) window.scrollTo(0, 0);
  if (route.focus) document.getElementById(`approval-${route.focus}`)?.scrollIntoView({ block: "center" });
  if (watch) loadDetail(watch);
}

async function loadDetail(id) {
  try {
    const detail = await getJson(`/api/cards/${encodeURIComponent(id)}`);
    if (ui.overlay?.name === "card" && ui.overlay.id === id) {
      ui.detail = detail;
      renderDrawer(false);
    }
  } catch (err) {
    if (ui.overlay?.name === "card") toast("Could not load the card", true);
  }
}

function urlKey(base64) {
  const padded = (base64 + "=".repeat((4 - (base64.length % 4)) % 4)).replace(/-/g, "+").replace(/_/g, "/");
  return Uint8Array.from(atob(padded), (c) => c.charCodeAt(0));
}

function isHomeScreenApp() {
  return window.navigator.standalone === true || window.matchMedia("(display-mode: standalone)").matches;
}

async function turnOnNotifications(button) {
  if (!("serviceWorker" in navigator) || !("PushManager" in window)) {
    toast(isHomeScreenApp() ? "This browser cannot get notifications" : "Add Pushpak to the Home Screen first, then open it from there", true);
    return;
  }
  if (!ui.snap?.vapid_key) { toast("Notifications are off on the Mac (web.push)", true); return; }
  button.disabled = true;
  try {
    const permission = await Notification.requestPermission();
    if (permission !== "granted") { toast("Notifications were not allowed", true); return; }
    const registration = await navigator.serviceWorker.ready;
    let subscription = await registration.pushManager.getSubscription();
    if (!subscription) {
      subscription = await registration.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: urlKey(ui.snap.vapid_key) });
    }
    await act("/api/push/subscribe", { subscription: subscription.toJSON() });
  } catch (err) {
    toast(`Could not turn on notifications: ${err.message || err}`, true);
  } finally {
    button.disabled = false;
  }
}

function connect() {
  if (ui.stream) ui.stream.close();
  const query = ui.watching ? `?watch=${encodeURIComponent(ui.watching)}` : "";
  const stream = new EventSource(`/api/events${query}`);
  ui.stream = stream;
  stream.addEventListener("open", () => { ui.offline = false; render(false); });
  stream.addEventListener("error", () => { ui.offline = true; render(false); });
  stream.addEventListener("snapshot", (event) => {
    const before = ui.snap;
    ui.snap = JSON.parse(event.data);
    ui.offline = false;
    render(false);
    const id = ui.overlay?.name === "card" ? ui.overlay.id : null;
    const card = id && cardById(id);
    const old = id && before?.cards.find((c) => c.id === id);
    if (card && old && (old.state !== card.state || old.step !== card.step)) loadDetail(id);
  });
  stream.addEventListener("screen", (event) => {
    const data = JSON.parse(event.data);
    if (data.id !== ui.watching) return;
    ui.screen = data.text;
    if (chat.mode === "screen") renderScreen();
    else if (chatCard()?.state === "needs_you") renderMessages(true);
  });
  stream.addEventListener("chat", (event) => takeChat(JSON.parse(event.data)));
}

function reconnectIfClosed() {
  if (document.visibilityState === "visible" && (!ui.stream || ui.stream.readyState === EventSource.CLOSED)) connect();
}

function setUpPullToRefresh() {
  let startY = null;
  let pulled = 0;
  const canPull = () => window.scrollY <= 0 && !ui.overlay && ui.tab !== "account";
  window.addEventListener("touchstart", (e) => {
    startY = canPull() ? e.touches[0].clientY : null;
    pulled = 0;
  }, { passive: true });
  window.addEventListener("touchmove", (e) => {
    if (startY === null) return;
    pulled = Math.max(0, e.touches[0].clientY - startY);
    const indicator = $("pull");
    if (!indicator) return;
    indicator.style.height = `${Math.min(pulled, PULL_TRIGGER_PX) / 2}px`;
    indicator.textContent = pulled >= PULL_TRIGGER_PX ? "Release to refresh" : "Pull to refresh";
  }, { passive: true });
  window.addEventListener("touchend", () => {
    const indicator = $("pull");
    if (indicator) indicator.style.height = "0";
    if (startY !== null && pulled >= PULL_TRIGGER_PX && !ui.snap?.refresh.running) refresh(null);
    startY = null;
  });
}

function dragStartsHere(target, body) {
  if (target.closest(".drawer-handle")) return true;
  if (target.closest("textarea, input, pre, .carousel")) return false;
  return body.scrollTop <= 0;
}

function setUpDrawerDrag() {
  const drawer = $("drawer");
  const body = $("drawer-body");
  let drag = null;
  drawer.addEventListener("touchstart", (e) => {
    drag = dragStartsHere(e.target, body) ? { startY: e.touches[0].clientY, startAt: performance.now(), dy: 0, active: false } : null;
  }, { passive: true });
  drawer.addEventListener("touchmove", (e) => {
    if (!drag) return;
    const dy = e.touches[0].clientY - drag.startY;
    if (!drag.active) {
      if (dy < 0) { drag = null; return; }
      if (dy === 0) return;
      drag.active = true;
      drawer.classList.add("dragging");
    }
    e.preventDefault();
    drag.dy = Math.max(0, dy);
    drawer.style.transform = `translateY(${drag.dy}px)`;
  }, { passive: false });
  const finish = () => {
    if (!drag?.active) { drag = null; return; }
    drawer.classList.remove("dragging");
    const speed = drag.dy / Math.max(1, performance.now() - drag.startAt);
    const flicked = drag.dy > DRAG_FLICK_PX && speed > DRAG_FLICK_SPEED;
    if (drag.dy > DRAG_CLOSE_PX || flicked) closeOverlay();
    else drawer.style.transform = "";
    drag = null;
  };
  drawer.addEventListener("touchend", finish);
  drawer.addEventListener("touchcancel", finish);
  const scrim = $("scrim");
  scrim.addEventListener("click", closeOverlay);
  scrim.addEventListener("touchmove", (e) => e.preventDefault(), { passive: false });
  document.addEventListener("keydown", (e) => { if (e.key === "Escape") closeOverlay(); });
}

function start() {
  window.addEventListener("hashchange", onRoute);
  document.addEventListener("visibilitychange", reconnectIfClosed);
  if ("serviceWorker" in navigator) {
    navigator.serviceWorker.register("/sw.js").catch(() => {});
    navigator.serviceWorker.addEventListener("message", (event) => {
      if (event.data?.open) location.hash = new URL(event.data.open, location.href).hash;
    });
  }
  setUpPullToRefresh();
  setUpDrawerDrag();
  window.addEventListener("resize", () => { if (chat.id) renderChat(); });
  setInterval(() => { if (ui.snap) renderView(); }, CLOCK_TICK_MS);
  connect();
  onRoute();
}

start();
