"use strict";
process.env.TZ = "Asia/Almaty";
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

const scripts = ["app.js", "viewer.js", "dashboard.js", "tempo.js"].map(name => fs.readFileSync(path.join(__dirname, "../src", name), "utf8"));

function load() {
  const nodes = new Map();
  const node = tag => ({
    tagName: tag?.toUpperCase(), children: [], dataset: {}, style: {}, value: "", textContent: "",
    classList: { add() {}, remove() {}, toggle() {}, contains: () => false },
    addEventListener() {}, setAttribute() {}, focus() {}, close() {},
    append(...items) {
      this.children.push(...items);
      for (const item of items) if (typeof item === "object") item.parentElement = this;
    },
    replaceChildren(...items) { this.children = items; },
  });
  const sent = [];
  const window = { addEventListener() {}, ipc: { postMessage: raw => sent.push(JSON.parse(raw)) } };
  const document = {
    body: node("body"),
    addEventListener() {},
    createElement: node, createTextNode: text => text,
    getElementById(id) {
      if (!nodes.has(id)) nodes.set(id, node());
      return nodes.get(id);
    },
  };
  const context = vm.createContext({ window, document, setTimeout, clearTimeout });
  for (const script of scripts) vm.runInContext(script, context);
  const call = (name, ...args) => {
    context.args = args;
    return vm.runInContext(`${name}(...args)`, context);
  };
  return { call, sent, el: document.getElementById, run: code => vm.runInContext(code, context) };
}

test("крестик убирает только свой фильтр", () => {
  const { call, run } = load();
  run('statusOptions = [{ id: "3", name: "В процессе" }]; projectNames.set("DX", "Desk")');
  const filters = { assignee: "mine", statuses: ["3", "4"], projects: ["DX"], priority: "High" };
  const chips = JSON.parse(JSON.stringify(call("activeFilters", filters)));
  assert.deepEqual(chips, [
    ["Назначено мне", { ...filters, assignee: "any" }],
    ["В процессе", { ...filters, statuses: ["4"] }],
    ["Статус 4", { ...filters, statuses: ["3"] }],
    ["Desk (DX)", { ...filters, projects: [] }],
    ["Приоритет: High", { ...filters, priority: "" }],
  ]);
  assert.equal(call("activeFilters", { assignee: "any", statuses: [], projects: [], priority: "" }).length, 0);
});

test("фильтры по умолчанию не ограничивают проекты", () => {
  const { run } = load();
  assert.equal(run("filterQuery(filterSettings)"), run("defaultJql"));
});

test("выполненные задачи видны, только если отмечен такой статус", () => {
  const { run, call } = load();
  const query = changes => call("filterQuery", { ...run("defaultFilters()"), ...changes });
  assert.match(run("defaultJql"), /AND statusCategory != 3 ORDER BY/);
  assert.equal(query({ assignee: "any" }), "statusCategory != 3 ORDER BY updated DESC, key DESC");
  assert.equal(query({ statuses: ["10001"] }), "assignee = currentUser() AND status in (10001) ORDER BY updated DESC, key DESC");
});

test("выход сбрасывает фильтры", () => {
  const { run, el } = load();
  run('filterSettings = { assignee: "any", statuses: ["1"], projects: ["DX"], priority: "High" }');
  el("filters").textContent = "Фильтры · 1";
  el("logout").onclick();
  assert.equal(run("filterQuery(filterSettings)"), run("defaultJql"));
  assert.equal(el("filters").textContent, "Фильтры");
});

test("поиск отличает JQL от обычного текста", () => {
  const { call } = load();
  for (const jql of [
    "project = DX", "assignee=currentUser()", 'summary ~ "vpn"', "status in (1, 2)", "status not in (Done)",
    "sprint in openSprints()", "resolution is EMPTY", "(project = DX OR project = AB)", "NOT status = Done",
    '"Epic Link" = DX-1', "cf[10010] > 5", "status was Open", "order by created",
  ]) assert.equal(call("looksLikeJql", jql), true, jql);
  for (const text of ["vpn не работает", "server is down", "server was down", "ошибка в отчёте", "log in failed", "order 15"]) {
    assert.equal(call("looksLikeJql", text), false, text);
  }
});

test("текст превращается в безопасный запрос", () => {
  const { call } = load();
  assert.equal(call("textQuery", "VPN: не работает?"), 'text ~ "vpn не работает" ORDER BY updated DESC, key DESC');
  assert.equal(call("textQuery", 'a" OR -b'), 'text ~ "a or b" ORDER BY updated DESC, key DESC');
  assert.equal(call("textQuery", "?!"), null);
});

test("форма поиска отправляет текст, JQL и ключ по-разному", () => {
  const { el, sent } = load();
  const search = value => {
    el("jql").value = value;
    el("query").onsubmit({ preventDefault() {} });
    return sent.filter(({ action }) => action !== "permissions").at(-1);
  };
  assert.match(search("vpn не работает").jql, /^text ~ "vpn не работает"/);
  assert.equal(search("project = DX").jql, "project = DX");
  assert.deepEqual({ ...search("dx-7"), id: 0 }, { id: 0, action: "issue", key: "DX-7" });
});

test("дата и время переводятся между Jira и полем ввода", () => {
  const { call } = load();
  assert.equal(call("toLocalInput", "2026-12-01T10:00:00.000+0000"), "2026-12-01T15:00");
  assert.equal(call("toJiraDateTime", "2026-12-01T15:00"), "2026-12-01T10:00:00.000+0000");
  assert.equal(call("toLocalInput", null), "");
});

test("первый адрес в списке выбран, сохранённый токен не передаётся в интерфейс", () => {
  const { call, el, sent } = load();
  assert.equal(sent[0].action, "servers");
  call("showServers", {
    canRemember: true,
    servers: [{ url: "https://a.example/jira/", tokenSaved: true }, { url: "https://b.example/", tokenSaved: false }],
  });
  assert.equal(el("server").value, "https://a.example/jira/");
  assert.equal(el("server").children[0].textContent, "a.example/jira");
  assert.equal(el("remember").checked, true);
  assert.equal(el("token").value, "");
  el("connect").onsubmit({ preventDefault() {} });
  assert.deepEqual({ ...sent.at(-1), id: 0 }, {
    id: 0, action: "connect", server: "https://a.example/jira/", token: "", remember: true,
  });
});

test("без токена и без адреса запрос не уходит", () => {
  const { call, el, sent } = load();
  call("showServers", { canRemember: true, servers: [{ url: "https://b.example/", tokenSaved: false }] });
  const before = sent.length;
  el("connect").onsubmit({ preventDefault() {} });
  el("server").value = "";
  el("connect").onsubmit({ preventDefault() {} });
  assert.equal(sent.length, before);
});

test("избранные доски идут первыми и не повторяются", () => {
  const { call } = load();
  const board = (id, name) => ({ id, name });
  const groups = call("boardGroups", [board(2, "Scanners")], [board(1, "Support"), board(2, "Scanners"), board(3, "Scanners_2")], " scan ");
  assert.deepEqual(Array.from(groups.favorites, ({ id }) => id), [2]);
  assert.deepEqual(Array.from(groups.others, ({ id }) => id), [3]);
});

test("шаблон не стирает набранный текст", () => {
  const { call, run } = load();
  assert.equal(run("commentTemplates.length"), 0);
  const [first, second] = ["Добрый день!", "Спасибо!"];
  run(`commentTemplates = [{ name: "1", text: "${first}" }, { name: "2", text: "${second}" }]`);
  assert.equal(call("withTemplate", "", first), first);
  assert.equal(call("withTemplate", first, second), second);
  assert.equal(call("withTemplate", "Мой текст\n", first), `Мой текст\n\n${first}`);
});

test("видимость комментария: выбор уходит в Jira и не сбрасывается на всех", async () => {
  const { call, run, sent, el } = load();
  const settle = () => new Promise(resolve => setImmediate(resolve));
  const answer = async (action, reply) => {
    const { id } = sent.filter(item => item.action === action).at(-1);
    run("window").receiveJira({ id, ...reply });
    await settle();
  };
  const form = () => el("comment-form").children[0];
  const part = tag => form().children.flatMap(item => [item, ...item.children]).filter(item => item.tagName === tag);
  const audience = () => part("SELECT")[1];
  const submit = () => part("BUTTON").at(-1);
  const send = text => {
    part("TEXTAREA")[0].value = text;
    return form().onsubmit({ preventDefault() {} });
  };

  call("commentForm", "DX-1");
  assert.equal(submit().textContent, "Отправить всем");
  await answer("comment_audiences", { data: { roles: ["Analysts", "Staff"], groups: ["Staff"], complete: true, groupsLoaded: true } });
  assert.deepEqual(audience().children.slice(1).map(group => group.children.map(item => item.value)), [
    ['{"type":"role","value":"Analysts"}', '{"type":"role","value":"Staff"}'], ['{"type":"group","value":"Staff"}'],
  ]);
  audience().value = '{"type":"role","value":"Staff"}';
  audience().onchange();
  assert.equal(submit().textContent, "Отправить только для Staff");
  send("Тест");
  assert.deepEqual(JSON.parse(JSON.stringify(sent.at(-1).audience)), { type: "role", value: "Staff" });
  await answer("add_comment", { error: "Jira отклонила запрос" });
  assert.equal(submit().textContent, "Отправить только для Staff");

  // Список не загрузился, но выбор остаётся прежним.
  run("audienceLists.clear()");
  call("commentForm", "DX-1");
  await answer("comment_audiences", { error: "Нет сети" });
  assert.equal(audience().value, '{"type":"role","value":"Staff"}');
  assert.equal(submit().textContent, "Отправить только для Staff");
  call("commentForm", "DX-2");
  assert.equal(submit().textContent, "Отправить всем");

  // Полный список ролей закрыт: группы видны, а название роли можно ввести.
  await answer("comment_audiences", { data: { roles: [], groups: ["support"], complete: false, groupsLoaded: true } });
  const other = audience().children.at(-1);
  assert.equal(other.textContent, "Другая роль…");
  el("operation").showModal = () => { el("operation").open = true; };
  audience().value = other.value;
  audience().onchange();
  await settle();
  assert.equal(audience().value, '{"type":"all"}');
  assert.equal(submit().textContent, "Отправить всем");
  const dialogForm = el("operation-body").children[0];
  dialogForm.children[0].children[1].value = " Analysts ";
  dialogForm.onsubmit({ preventDefault() {} });
  assert.equal(audience().value, '{"type":"role","value":"Analysts"}');
  assert.equal(submit().textContent, "Отправить только для Analysts");
});

test("источник гаджета читается из любых настроек Jira", () => {
  const { call } = load();
  const source = prefs => ({ ...call("gadgetSource", prefs) });
  assert.deepEqual(source({ filterId: "12" }), { filter: "12", jql: "filter = 12" });
  assert.deepEqual(source({ projectOrFilterId: "filter-13", id: "13", type: "filter" }), { filter: "13", jql: "filter = 13" });
  assert.deepEqual(source({ projectOrFilterId: "", id: "14", type: "filter" }), { filter: "14", jql: "filter = 14" });
  assert.deepEqual(source({ projectOrFilterId: "project-15" }), { jql: "project = 15" });
  assert.equal(call("gadgetSource", { projectOrFilterId: "" }), null);
  assert.equal(call("gadgetSource", { filterId: "1 OR project = X" }), null);
});

test("вид гаджета определяется по модулю", () => {
  const { call } = load();
  const kind = (module, spec = "", prefs = {}) => call("gadgetKind", { module, spec, prefs });
  assert.equal(kind("jira-dashboard-items/filter-results"), "issues");
  assert.equal(kind("jira-dashboard-items/stats"), "stats");
  assert.equal(kind("jira-dashboard-items/two-dimensional-stats"), "matrix");
  assert.equal(kind("jira-dashboard-items/createdvsresolved"), "trend");
  assert.equal(kind("", "rest/gadgets/1.0/g/com.atlassian.jira.gadgets:recently-created-chart-gadget/gadgets/recently-created-gadget.xml"), "recent");
  assert.equal(kind("vendor/chart"), null);
});

test("подсчёт по полю даёт условия для перехода к задачам", () => {
  const { call } = load();
  const issue = fields => ({ fields });
  const ann = { name: "ann", key: "JIRAUSER1", displayName: "Анна" };
  const people = call("countBy", [issue({ assignee: ann }), issue({ assignee: null }), issue({ assignee: ann })], "assignee");
  assert.deepEqual(Array.from(people, ({ label, count, clause }) => [label, count, clause]), [
    ["Анна", 2, 'assignee = "ann"'], ["Не назначен", 1, "assignee IS EMPTY"],
  ]);
  const custom = call("countBy", [issue({ customfield_7: [{ id: "1", value: 'Банк "А"' }, { id: "2", value: "Б" }] })], "customfield_7");
  assert.equal(custom.find(({ label }) => label !== "Б").clause, 'cf[7] = "Банк \\"А\\""');
  const groups = call("topGroups", Array.from({ length: 13 }, (_, i) => ({ key: String(i), label: String(i), count: 1 })));
  assert.equal(groups.length, 11);
  assert.equal(groups.at(-1).count, 3);
});

test("даты раскладываются по неделям с понедельника", () => {
  const { call, run } = load();
  const now = run("new Date(2026, 11, 24, 12)");
  const rows = call("buckets", [["2026-12-20T20:00:00.000+0000", "2026-12-22T10:00:00.000+0000"], []], "weekly", 14, now);
  assert.deepEqual(Array.from(rows, ({ start, counts }) => [start.getDate(), counts[0]]), [[7, 0], [14, 0], [21, 2]]);
});

test("условие добавляется к запросу без потери скобок", () => {
  const { call } = load();
  assert.equal(call("andJql", "a = 1 OR b = 2 ORDER BY key", "c = 3"), "(a = 1 OR b = 2) AND c = 3");
  assert.equal(call("andJql", 'summary ~ "order by" ORDER BY key'), 'summary ~ "order by"');
});

test("инструкция по токену открывает страницу выбранной Jira", async () => {
  const { call, el, sent } = load();
  call("showServers", { canRemember: true, servers: [
    { url: "https://a.example/", tokenSaved: true }, { url: "https://b.example/", tokenSaved: false },
  ] });
  el("server").value = "https://b.example/";
  el("server").onchange();
  el("open-token-page").onclick();
  assert.deepEqual({ ...sent.at(-1), id: 0 }, { id: 0, action: "open_token_page", server: "https://b.example/" });
  el("server").value = el("new-server").value = "";
  const before = sent.length;
  el("open-token-page").onclick();
  assert.equal(sent.length, before);
});

test("время понимается в разных записях", () => {
  const { call } = load();
  const minutes = { "1ч 30м": 90, "1h30m": 90, "1:30": 90, "1,5": 90, "2": 120, "45 мин": 45, "2 часа": 120, "0.25ч": 15, "0": 0 };
  for (const [text, expected] of Object.entries(minutes)) assert.equal(call("parseTime", text), expected * 60, text);
  for (const text of ["", "час", "1ч abc", "1:75", "-1", "1д"]) assert.equal(call("parseTime", text), null, text);
  assert.equal(call("duration", 5400), "1ч 30м");
  assert.equal(call("duration", 0), "0ч");
});

test("табель складывает записи по задачам и дням", () => {
  const { call } = load();
  const entry = (key, day, seconds) => ({ issue: { key, summary: key }, started: `${day} 00:00:00.000`, timeSpentSeconds: seconds });
  const { rows, totals, total } = call("sheetRows", [
    entry("DX-10", "2026-12-01", 3600), entry("DX-9", "2026-12-01", 1800), entry("DX-10", "2026-12-01", 1800), entry("DX-10", "2026-12-02", 7200),
  ]);
  assert.deepEqual(Array.from(rows, row => [row.key, row.total]), [["DX-9", 1800], ["DX-10", 12600]]);
  assert.equal(rows[1].days["2026-12-01"].seconds, 5400);
  assert.deepEqual({ ...totals }, { "2026-12-01": 7200, "2026-12-02": 7200 });
  assert.equal(total, 14400);
});

test("щелчок по дню открывает сделанную запись, а не новую", () => {
  const { call, run } = load();
  run("opened = []; logTime = place => opened.push(['form', place.entry?.id]); chooseEntry = (place, entries) => opened.push(['list', entries.length])");
  const entry = (id, day) => ({ tempoWorklogId: id, issue: { key: "DX-1" }, started: `${day} 00:00:00.000`, timeSpentSeconds: 3600, comment: `Запись ${id}` });
  const [row] = call("sheetRows", [entry(5, "2026-12-01"), entry(6, "2026-12-02"), entry(7, "2026-12-02")]).rows;
  for (const day of ["2026-12-01", "2026-12-02", "2026-12-03"]) call("openCell", { key: "DX-1", date: day }, row.days[day]?.entries);
  assert.deepEqual(JSON.parse(JSON.stringify(run("opened"))), [["form", 5], ["list", 2], ["form", null]]);
  assert.equal(row.days["2026-12-01"].entries[0].comment, "Запись 5");
});

test("поля Tempo, которых нет в форме, не теряются", () => {
  const { call } = load();
  const saved = {
    _Account_: { name: "Account", workAttributeId: 1, type: "ACCOUNT", value: "OLD" }, _Hidden_: { name: "Hidden", workAttributeId: 2, value: "x" },
    _Clear_: { name: "Clear", workAttributeId: 3, value: "y" }, _Bill_: { name: "Bill", workAttributeId: 4, type: "BILLABLE_SECONDS", value: "1" },
  };
  const result = call("changedAttributes", saved, [
    { key: "_Account_", name: "Account", id: 1, value: "NEW" }, { key: "_Clear_", name: "Clear", id: 3, value: "" }, { key: "_Empty_", name: "Empty", id: 5, value: "" },
  ]);
  const values = Object.fromEntries(Object.entries(result).map(([key, { value }]) => [key, value]));
  assert.deepEqual(values, { _Account_: "NEW", _Hidden_: "x", _Clear_: "" });
});

test("выходные и праздники берутся из графика, без него считаются по календарю", () => {
  const { call, run } = load();
  const month = run("new Date(2026, 11, 1)");
  const plain = call("sheetDays", month, null);
  assert.equal(plain.length, 31);
  assert.match(plain[4].className, /off/);
  assert.doesNotMatch(plain[3].className, /off/);
  const days = call("sheetDays", month, { days: [
    { date: "2026-12-05", type: "WORKING_DAY" }, { date: "2026-12-16", type: "HOLIDAY", holiday: { name: "День независимости" } },
  ] });
  assert.doesNotMatch(days[4].className, /off/);
  assert.match(days[15].className, /holiday/);
  assert.equal(days[15].title, "16.12.2026, День независимости");
});

test("периоды табеля идут от новых к старым, дата понимается в обоих видах", () => {
  const { call, run } = load();
  assert.equal(call("tempoDate", { year: 2026, monthOfYear: 1, dayOfMonth: 5 }), "2026-01-05");
  assert.equal(call("tempoDate", 5), null);
  const day = shift => { const date = new Date(); date.setDate(date.getDate() + shift); return call("isoDate", date); };
  const item = (from, to, status) => ({ status, workedSeconds: 7200, requiredSeconds: 3600, period: { dateFrom: from, dateTo: to } });
  const periods = call("readPeriods", [item(day(-9), day(-3), "approved"), item(day(-2), day(4), "ready_to_submit"), { status: "open" }]);
  assert.deepEqual(Array.from(periods, ({ current, status }) => [current, status]), [[true, "ready_to_submit"], [false, "approved"]]);
  assert.deepEqual(Array.from(periods, run("canSubmit")), [true, false]);
});

test("ключ задачи берётся из начала строки", () => {
  const { call } = load();
  assert.equal(call("issueKey", "dx-12 · Название"), "DX-12");
  for (const text of ["Название DX-12", "DX-12-3", "DX", ""]) assert.equal(call("issueKey", text), null, text);
});

test("выпадающие списки видны и в Safari", () => {
  const html = fs.readFileSync(path.join(__dirname, "../src/index.html"), "utf8").replace(/\/\*.*?\*\//gs, "");
  assert.doesNotMatch(html, /::picker\(select\):/);
  assert.match(html, /select:open::picker\(select\) \{ opacity: 1/);
});

test("поиск в фильтрах оставляет подходящие и отмеченные пункты", () => {
  const { call } = load();
  const item = (textContent, checked = false) => ({ textContent, hidden: false, querySelector: () => ({ checked }) });
  const rows = [item("На согласовании"), item("Учёт (DX)"), item("Best Case", true)];
  const list = { style: {}, offsetHeight: 200, querySelectorAll: () => rows };
  const { input, nothing } = call("optionSearch", list, "Найти статус");
  const search = text => {
    input.value = text;
    input.oninput();
    return rows.map(({ hidden }) => !hidden);
  };
  assert.deepEqual(search("СОГЛАС"), [true, false, true]);
  assert.deepEqual(search("dx учет"), [false, true, true]);
  assert.equal(nothing.hidden, true);
  assert.deepEqual(search("нет такого"), [false, false, true]);
  assert.equal(nothing.hidden, false);
  assert.deepEqual(search(""), [true, true, true]);
  assert.equal(nothing.hidden, true);
  let stopped = false;
  input.onkeydown({ key: "Enter", preventDefault: () => { stopped = true; } });
  assert.ok(stopped);
});

test("в программе нет чужих данных", () => {
  const { run } = load();
  assert.equal(run("servers.length + commentTemplates.length + homeGadgets.length"), 0);
  const sources = ["index.html", "app.js", "dashboard.js", "tempo.js", "jira.rs", "store.rs"]
    .map(name => fs.readFileSync(path.join(__dirname, "../src", name), "utf8")).join("\n");
  const hosts = [...sources.matchAll(/https:\/\/([a-z0-9.-]+)/gi)].map(([, host]) => host.toLowerCase());
  for (const host of hosts) assert.match(host, /(^|\.)(example(\.com)?|a|b|user|localhost|team\.atlassian\.net)$/, host);
});

test("вид просмотра зависит от расширения файла", () => {
  const { call } = load();
  for (const [name, kind] of [
    ["Скрин.PNG", "image"], ["a.b.pdf", "pdf"], ["отчёт.docx", "word"], ["план.xlsx", "table"],
    ["выгрузка.csv", "csv"], ["server.log", "text"], ["запись.mp4", "video"],
    ["слайды.pptx", undefined], ["pdf", undefined], ["архив.zip", undefined], ["a.pdf.exe", undefined],
  ]) assert.equal(call("previewKind", name), kind, name);
});

test("CSV читается с разными разделителями и кавычками", () => {
  const { call } = load();
  const rows = text => JSON.parse(JSON.stringify(call("parseCsv", text).rows));
  assert.deepEqual(rows('a;b\r\n1,5;"x;""y""\nz"\r\n'), [["a", "b"], ["1,5", 'x;"y"\nz']]);
  assert.deepEqual(rows("a,b\n1,"), [["a", "b"], ["1", ""]]);
  assert.deepEqual(rows(""), []);
  assert.equal(call("parseCsv", "a\n".repeat(2000)).cut, false);
  assert.equal(call("parseCsv", "a\n".repeat(2001)).cut, true);
});

test("столбцы таблицы подписаны как в Excel", () => {
  const { call } = load();
  assert.deepEqual([0, 25, 26, 51, 52, 701, 702].map(index => call("columnName", index)), ["A", "Z", "AA", "AZ", "BA", "ZZ", "AAA"]);
});

test("текст комментария делится на картинки, файлы и ссылки", () => {
  const { call } = load();
  const file = (id, filename) => ({ id: String(id), filename, size: 10 });
  const files = [file(9, "Снимок экрана (1).png"), file(10, "Снимок экрана (1).png"), file(3, "отчёт.docx"), file(4, "архив.zip"), file(5, "\u0438\u0306.png")];
  const parts = text => Array.from(call("textParts", text, files), ({ type, text: shown, url, file: found }) => [type, shown, url ?? found?.id].filter(Boolean));
  assert.deepEqual(parts("До !Снимок экрана (1).png|thumbnail! после"), [["text", "До "], ["image", "Снимок экрана (1).png", "10"], ["text", " после"]]);
  assert.deepEqual(parts("!й.png|width=30,height=20!"), [["image", "\u0438\u0306.png", "5"]]);
  assert.deepEqual(parts("[^отчёт.docx] [сборка|^архив.zip]"), [["file", "отчёт.docx", "3"], ["text", " "], ["file", "сборка", "4"]]);
  assert.deepEqual(parts("!отчёт.docx!"), [["file", "отчёт.docx", "3"]]);
  assert.deepEqual(parts("Ура! Смотри (https://a.example/x_(1)). Да!"), [
    ["text", "Ура! Смотри ("], ["link", "https://a.example/x_(1)", "https://a.example/x_(1)"], ["text", "). Да!"],
  ]);
  assert.deepEqual(parts("[портал|https://a.example/?a=1&b=2|smart-link]"), [["link", "портал", "https://a.example/?a=1&b=2"]]);
  assert.deepEqual(parts("!https://a.example/a.png!").find(([type]) => type === "link")[2], "https://a.example/a.png");
  for (const text of ["", "Привет! Как дела! [нет] [^нет.pdf]", "{code}https://a.example !й.png!{code}", "[x|javascript:alert(1)] file:///etc"]) {
    assert.equal(parts(text).map(([, shown]) => shown).join(""), text);
    assert.equal(parts(text).every(([type]) => type === "text"), true, text);
  }
});

test("недостающий файл комментария обновляет список вложений", () => {
  const { call } = load();
  const files = [{ id: "1", filename: "a.png", size: 1 }];
  assert.equal(call("missesFile", "!a.png! [^a.png] Привет! Да!", files), false);
  assert.equal(call("missesFile", "!новая.png|thumbnail!", files), true);
  assert.equal(call("missesFile", "[^новый.pdf]", files), true);
});

test("блок вложений свёрнут у новой задачи и не сворачивается при обновлении", () => {
  const { call, el } = load();
  const issue = key => ({ key, fields: { attachment: [{ id: "1", filename: "a.png", size: 1 }] } });
  call("renderCardFiles", issue("DX-1"));
  assert.equal(el("card-files").open, false);
  assert.equal(el("card-files-title").textContent, "Вложения (1)");
  el("card-files").open = true;
  call("renderCardFiles", issue("DX-1"));
  assert.equal(el("card-files").open, true);
  call("renderCardFiles", issue("DX-2"));
  assert.equal(el("card-files").open, false);
});

test("обновление предлагает установщик только для своей системы", async () => {
  const check = async data => {
    const { sent, el, run } = load();
    run("dialog.showModal = () => { dialog.open = true }; checkUpdate()");
    await new Promise(setImmediate);
    const { id } = sent.find(({ action }) => action === "check_update");
    run(`window.receiveJira(${JSON.stringify({ id, ...data })})`);
    await new Promise(setImmediate);
    const all = node => [node, ...(node.children ?? []).flatMap(all)];
    const nodes = all(el("operation-body"));
    return { sent, text: nodes.map(node => node.textContent).join("\n"), answer: async (action, data) => {
      const { id } = sent.findLast(item => item.action === action);
      run(`window.receiveJira(${JSON.stringify({ id, ...data })})`);
      await new Promise(setImmediate);
    }, find: text => nodes.find(node => node.textContent === text), state: () => nodes.map(node => node.textContent).join("\n"),
    count: action => sent.filter(item => item.action === action).length };
  };
  const url = "https://github.com/o/r/releases/download/v2.0.0/D-x64.msi";
  const update = { version: "2.0.0", url, notes: [{ version: "2.0.0", text: "Новая кнопка" }] };
  const fresh = await check({ data: { current: "1.0.0", system: "Windows", update, waiting: null } });
  assert.match(fresh.text, /Вышла версия 2\.0\.0[^]*Новая кнопка/);
  // Скачивание начинается само, а установка только по кнопке.
  assert.equal(fresh.count("download_update"), 1);
  assert.equal(fresh.find("Установить").hidden, true);
  await fresh.answer("download_update", { error: "Нет сети." });
  assert.equal(fresh.find("Установить").hidden, true);
  fresh.find("Скачать в браузере").onclick();
  assert.equal(fresh.sent.at(-1).url, url);
  // Файл без подписи автора в браузере скачивать не предлагаем.
  fresh.find("Скачать ещё раз").onclick();
  await fresh.answer("download_update", { error: "Подпись обновления не подтверждена." });
  assert.equal(fresh.find("Скачать в браузере").hidden, true);
  assert.equal(fresh.find("Установить").hidden, true);
  fresh.find("Скачать ещё раз").onclick();
  await fresh.answer("download_update", { data: { version: "2.0.0" } });
  assert.match(fresh.state(), /Версия 2\.0\.0 скачана\. Установить сейчас\?/);
  assert.equal(fresh.find("Установить").hidden, false);
  assert.equal(fresh.count("install_update"), 0);
  fresh.find("Установить").onclick();
  assert.equal(fresh.count("install_update"), 1);

  const latest = await check({ data: { current: "2.0.0", system: "Mac", update: null, waiting: null } });
  assert.match(latest.text, /У вас последняя версия, 2\.0\.0/);
  assert.equal(latest.count("download_update"), 0);

  const foreign = await check({ data: { current: "1.0.0", system: "Windows", update: null, waiting: "2.0.0" } });
  assert.match(foreign.text, /установщика для Windows в ней пока нет/);
  assert.doesNotMatch(foreign.text, /последняя версия/);
  assert.equal(foreign.count("download_update"), 0);

  const offline = await check({ error: "Не удалось подключиться к GitHub." });
  assert.match(offline.text, /Все версии/);
});

test("о новой версии сообщает строка вверху, а щелчок не закрывает начатое", async () => {
  const { sent, el, run } = load();
  el("update-news").hidden = true;
  run('window.updateFound("2.0.0")');
  assert.equal(el("update-news").hidden, false);
  assert.match(el("update-text").textContent, /2\.0\.0/);
  const checks = () => sent.filter(({ action }) => action === "check_update").length;
  run("dialog.open = true; window.openUpdate()");
  await new Promise(setImmediate);
  assert.equal(checks(), 0);
  run("dialog.open = false; dialog.showModal = () => { dialog.open = true }; window.openUpdate()");
  await new Promise(setImmediate);
  assert.equal(checks(), 1);
});
