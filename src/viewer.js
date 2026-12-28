"use strict";

// Просмотр вложений внутри приложения. Содержимое файлов чужое, поэтому оно
// никогда не вставляется в страницу как HTML.

const previewKinds = {
  image: "png jpg jpeg gif webp bmp svg ico tif tiff heic",
  video: "mp4 m4v mov webm",
  audio: "mp3 m4a wav ogg",
  pdf: "pdf",
  word: "docx docm",
  table: "xlsx xlsm xls xlsb ods",
  csv: "csv tsv",
  text: "txt log md json xml yml yaml ini conf cfg properties sql html css js ts py java sh bat ps1",
};
const imageTypes = { jpg: "jpeg", svg: "svg+xml", ico: "x-icon", tif: "tiff" };
const mediaTypes = { mp4: "video/mp4", m4v: "video/mp4", mov: "video/quicktime", webm: "video/webm", mp3: "audio/mpeg", m4a: "audio/mp4", wav: "audio/wav", ogg: "audio/ogg" };
const maxText = 1_000_000;
const maxRows = 2000;

const extension = name => name.includes(".") ? name.split(".").at(-1).toLowerCase() : "";
const previewKind = name => Object.keys(previewKinds).find(kind => previewKinds[kind].split(" ").includes(extension(name)));
// Тот же список проверяет и программа, прежде чем передать файл системе.
const opensOutside = name => !document.body.classList.contains("mobile-client")
  && /\.(pdf|docx|xlsx|pptx|odt|ods|odp|tif|tiff|csv|rtf|png|jpg|jpeg|gif|webp|bmp|txt|log|md)$/i.test(name);
const fileBytes = encoded => Uint8Array.from(atob(encoded), character => character.charCodeAt(0));

function saveFile(name, bytes, parent) {
  const url = URL.createObjectURL(new Blob([bytes], { type: "application/octet-stream" }));
  const link = document.createElement("a");
  link.href = url;
  link.download = name;
  parent.append(link);
  link.click();
  link.remove();
  setTimeout(() => URL.revokeObjectURL(url), 60000);
}

const viewer = el("viewer");
const stage = el("viewer-stage");
let viewerFiles = [];
let viewerIndex = 0;
let viewerId = 0;
let viewerBytes = null;
let viewerZoom = 1;
let applyZoom = null;
let viewerCleanup = [];

function openViewer(files, file) {
  viewerFiles = files.filter(({ filename, size }) => previewKind(filename) && size <= 8 * 1024 * 1024);
  viewerIndex = viewerFiles.indexOf(file);
  viewer.showModal();
  showFile();
}

function clearViewer() {
  viewerId++;
  viewerBytes = applyZoom = null;
  viewerCleanup.splice(0).forEach(run => run());
  stage.replaceChildren();
  stage.classList.remove("center");
}

function viewerNote(text, error = false, busy = false) {
  const note = document.createElement("p");
  note.className = "viewer-note";
  note.classList.toggle("error", error);
  note.classList.toggle("busy", busy);
  note.setAttribute("role", "status");
  note.textContent = text;
  stage.classList.add("center");
  stage.replaceChildren(note);
}

function setZoom(factor) {
  viewerZoom = Math.min(6, Math.max(0.25, factor));
  // Середина видимой части остаётся на месте.
  const x = (stage.scrollLeft + stage.clientWidth / 2) / stage.scrollWidth;
  const y = (stage.scrollTop + stage.clientHeight / 2) / stage.scrollHeight;
  applyZoom?.();
  stage.scrollLeft = x * stage.scrollWidth - stage.clientWidth / 2;
  stage.scrollTop = y * stage.scrollHeight - stage.clientHeight / 2;
}

async function showFile() {
  clearViewer();
  const id = viewerId;
  const active = () => viewerId === id && viewer.open;
  const file = viewerFiles[viewerIndex];
  const kind = previewKind(file.filename);
  const count = viewerFiles.length;
  viewerZoom = 1;
  el("viewer-title").textContent = el("viewer-title").title = file.filename;
  el("viewer-info").textContent = `${count > 1 ? `${viewerIndex + 1} из ${count} · ` : ""}${Math.ceil(file.size / 1024)} КиБ`;
  el("viewer-prev").hidden = el("viewer-next").hidden = count < 2;
  el("viewer-prev").disabled = viewerIndex === 0;
  el("viewer-next").disabled = viewerIndex === count - 1;
  el("viewer-in").hidden = el("viewer-out").hidden = !["image", "pdf", "word"].includes(kind);
  el("viewer-outside").hidden = !opensOutside(file.filename);
  el("viewer-save").disabled = true;
  viewerNote("Загрузка файла…", false, true);
  try {
    const args = { attachment: Number(file.id) };
    const reply = await request("download", args);
    if (!active()) return;
    if (reply.error) throw new Error(reply.error);
    viewerBytes = fileBytes(reply.data.encoded);
    el("viewer-save").disabled = false;
    const show = { image: showImage, video: showMedia, audio: showMedia, pdf: showPdf, word: showWord, table: showWorkbook, csv: showCsv, text: showText }[kind];
    await show(viewerBytes, file, active, args);
  } catch (error) {
    if (!active()) return;
    applyZoom = null;
    const hint = el("viewer-outside").hidden ? "Файл можно скачать." : "Файл можно скачать или открыть в другой программе.";
    viewerNote(`${error.message} ${viewerBytes ? hint : ""}`, true);
  }
}

function place(...nodes) {
  stage.classList.remove("center");
  stage.replaceChildren(...nodes);
  stage.scrollTop = stage.scrollLeft = 0;
}

function blobUrl(bytes, type) {
  const url = URL.createObjectURL(new Blob([bytes], { type }));
  viewerCleanup.push(() => URL.revokeObjectURL(url));
  return url;
}

async function showImage(bytes, file, active) {
  const suffix = extension(file.filename);
  const image = document.createElement("img");
  image.alt = file.filename;
  image.src = blobUrl(bytes, "image/" + (imageTypes[suffix] ?? suffix));
  await image.decode().catch(() => { throw new Error("Не удалось показать эту картинку."); });
  if (!active()) return;
  // У SVG без размеров ширина нулевая.
  const width = image.naturalWidth || 800;
  const height = image.naturalHeight || 600;
  place(image);
  stage.classList.add("center");
  applyZoom = () => {
    const fit = Math.min(1, (stage.clientWidth - 36) / width, (stage.clientHeight - 36) / height);
    image.style.width = width * fit * viewerZoom + "px";
  };
  applyZoom();
  image.ondblclick = () => setZoom(viewerZoom === 1 ? 2.5 : 1);
}

async function showMedia(bytes, file, active) {
  const media = document.createElement(previewKind(file.filename));
  media.controls = true;
  media.src = blobUrl(bytes, mediaTypes[extension(file.filename)]);
  viewerCleanup.push(() => { media.pause(); media.removeAttribute("src"); media.load(); });
  await new Promise((resolve, reject) => {
    media.onloadedmetadata = resolve;
    media.onerror = () => reject(new Error("Не удалось воспроизвести этот файл."));
  });
  if (!active()) return;
  place(media);
  stage.classList.add("center");
}

const viewerParts = new Map();
const partLoaded = new Map();
window.viewerPartLoaded = name => partLoaded.get(name)?.();

/** Загружает библиотеку просмотра. Повторный вызов берёт уже загруженную. */
function viewerPart(name, module = false) {
  if (!viewerParts.has(name)) {
    const loading = (async () => {
      const { data, error } = await request("viewer_part", { name });
      if (error) throw new Error(error);
      await new Promise((resolve, reject) => {
        const failed = () => reject(new Error("Не удалось запустить просмотр этого типа файлов."));
        const timer = setTimeout(failed, 15000);
        partLoaded.set(name, () => { clearTimeout(timer); resolve(); });
        const script = document.createElement("script");
        if (module) script.type = "module";
        script.textContent = `${data}\n;globalThis.viewerPartLoaded("${name}");`;
        document.head.append(script);
      });
    })();
    viewerParts.set(name, loading);
    loading.catch(() => viewerParts.delete(name));
  }
  return viewerParts.get(name);
}

// Декодеры сканов приходят из программы: сети у страницы нет.
class ViewerBinaryData {
  async fetch({ filename }) {
    const { data, error } = await request("viewer_part", { name: filename });
    if (error) throw new Error(error);
    return fileBytes(data);
  }
}

async function showPdf(bytes, file, active) {
  await viewerPart("pdf-worker", true);
  await viewerPart("pdf", true);
  if (!active()) return;
  const { getDocument, TextLayer } = window.pdfjsLib;
  // Библиотека забирает массив себе, а он ещё нужен кнопке «Скачать».
  const task = getDocument({ data: bytes.slice(), BinaryDataFactory: ViewerBinaryData, wasmUrl: "viewer/", useWorkerFetch: false, enableXfa: false, verbosity: 0 });
  viewerCleanup.push(() => task.destroy());
  const pdf = await task.promise.catch(error => {
    throw new Error(error?.name === "PasswordException" ? "Этот PDF защищён паролем." : "Не удалось прочитать этот PDF.");
  });
  const first = await pdf.getPage(1);
  if (!active()) return;
  const base = first.getViewport({ scale: 1 });
  el("viewer-info").textContent += ` · страниц: ${pdf.numPages}`;

  const pages = Array.from({ length: pdf.numPages }, (_, index) => {
    const node = document.createElement("div");
    node.className = "pdf-page";
    node.setAttribute("aria-label", `Страница ${index + 1}`);
    return { node, number: index + 1, size: base, visible: false, drawn: 0, job: null };
  });
  const scale = () => Math.min(1.6, (stage.clientWidth - 36) / base.width) * viewerZoom;
  const layout = page => {
    page.node.style.width = page.size.width * scale() + "px";
    page.node.style.height = page.size.height * scale() + "px";
  };

  async function draw(page) {
    const wanted = scale();
    if (page.drawn === wanted) return;
    page.job?.cancel();
    page.drawn = wanted;
    const current = () => active() && page.visible && page.drawn === wanted;
    try {
      const source = await pdf.getPage(page.number);
      if (!current()) return;
      page.size = source.getViewport({ scale: 1 });
      layout(page);
      const viewport = source.getViewport({ scale: wanted });
      // Слишком большой холст браузер не рисует, поэтому его площадь ограничена.
      const density = Math.min(window.devicePixelRatio || 1, Math.sqrt(16e6 / (viewport.width * viewport.height)));
      const canvas = document.createElement("canvas");
      canvas.width = Math.floor(viewport.width * density);
      canvas.height = Math.floor(viewport.height * density);
      page.job = source.render({ canvas, viewport, transform: [density, 0, 0, density, 0, 0] });
      await page.job.promise;
      if (!current()) return;
      const text = document.createElement("div");
      text.className = "pdf-text";
      text.style.setProperty("--total-scale-factor", wanted);
      page.node.replaceChildren(canvas, text);
      await new TextLayer({ textContentSource: source.streamTextContent(), container: text, viewport }).render();
    } catch (error) {
      if (!current() || error?.name === "RenderingCancelledException") return;
      page.node.textContent = "";
      page.node.append(Object.assign(document.createElement("p"), { className: "error", textContent: `Не удалось показать страницу ${page.number}.` }));
    }
  }

  // Рисуются только страницы рядом с видимой частью, остальные освобождают память.
  const observer = new IntersectionObserver(entries => {
    for (const { target, isIntersecting } of entries) {
      const page = pages.find(({ node }) => node === target);
      page.visible = isIntersecting;
      if (isIntersecting) draw(page);
      else {
        page.job?.cancel();
        page.drawn = 0;
        page.node.replaceChildren();
      }
    }
  }, { root: stage, rootMargin: "600px" });
  viewerCleanup.push(() => observer.disconnect());
  pages.forEach(layout);
  place(...pages.map(({ node }) => node));
  pages.forEach(({ node }) => observer.observe(node));
  applyZoom = () => {
    pages.forEach(layout);
    pages.filter(({ visible }) => visible).forEach(draw);
  };
}

async function showWord(bytes, file, active) {
  await viewerPart("jszip");
  await viewerPart("docx");
  if (!active()) return;
  const content = document.createElement("div");
  const styles = document.createElement("div");
  try {
    await window.docx.renderAsync(bytes, content, styles, { ignoreFonts: true, useBase64URL: true, renderAltChunks: false });
  } catch {
    throw new Error("Не удалось прочитать этот документ Word.");
  }
  if (!active()) return;
  // Ссылка из документа не должна ничего открывать в самом приложении.
  for (const link of content.querySelectorAll("a[href]")) {
    const address = link.getAttribute("href");
    link.removeAttribute("href");
    if (/^(https?|mailto):/i.test(address)) link.title = address;
  }
  content.querySelectorAll("iframe, script, object, embed").forEach(node => node.remove());
  // Маркеры списков записаны кодами шрифтов Symbol и Wingdings, которых может не быть.
  const bullets = { "\uf0b7": "•", "\uf0a7": "▪", "\uf0fc": "✓", "\uf0d8": "➢" };
  for (const style of styles.querySelectorAll("style")) {
    style.textContent = style.textContent
      .replace(/[\uf000-\uf0ff]/g, mark => bullets[mark] ?? "•")
      .replace(/font-family:\s*"?(?:Symbol|Wingdings)[^;}]*/g, "font-family: inherit");
  }
  const own = document.createElement("style");
  own.textContent = ".docx-wrapper { background: none; padding: 0 } .docx-wrapper > section.docx { box-shadow: none; margin-bottom: 14px }";
  const host = document.createElement("div");
  host.className = "word-page";
  // В отдельном дереве стили документа не затрагивают приложение.
  host.attachShadow({ mode: "open" }).append(styles, own, content);
  place(host);
  const width = host.offsetWidth;
  applyZoom = () => { host.style.zoom = Math.min(1, (stage.clientWidth - 36) / width) * viewerZoom; };
  applyZoom();
}

async function showWorkbook(bytes, file, active, args) {
  const { data, error } = await request("read_table", args);
  if (!active()) return;
  if (error) throw new Error(error);
  showSheets(data.sheets);
}

function showSheets(sheets) {
  const tabs = document.createElement("div");
  tabs.className = "viewer-tabs";
  const body = document.createElement("div");
  const choose = index => {
    [...tabs.children].forEach((tab, number) => tab.setAttribute("aria-pressed", number === index));
    body.replaceChildren(...sheetTable(sheets[index]));
    stage.scrollTop = stage.scrollLeft = 0;
  };
  tabs.append(...sheets.map(({ name }, index) => button(name, () => choose(index))));
  tabs.hidden = sheets.length < 2;
  place(tabs, body);
  choose(0);
}

function columnName(index) {
  let name = "";
  for (let rest = index + 1; rest > 0; rest = Math.floor((rest - 1) / 26)) name = String.fromCharCode(65 + (rest - 1) % 26) + name;
  return name;
}

function sheetTable({ rows, cut }) {
  const note = document.createElement("p");
  note.className = "muted";
  if (!rows.length) {
    note.textContent = "На этом листе нет данных.";
    return [note];
  }
  const cell = (tag, text, className) => {
    const node = document.createElement(tag);
    node.textContent = text;
    if (className) node.className = className;
    return node;
  };
  const width = rows.reduce((most, row) => Math.max(most, row.length), 0);
  const table = document.createElement("table");
  table.className = "grid-table";
  const head = document.createElement("tr");
  head.append(cell("th", ""), ...Array.from({ length: width }, (_, index) => cell("th", columnName(index))));
  table.append(head, ...rows.map((row, index) => {
    const line = document.createElement("tr");
    line.append(cell("th", index + 1), ...Array.from({ length: width }, (_, column) => {
      const value = row[column] ?? "";
      return Array.isArray(value) ? cell("td", value[0], "number") : cell("td", value);
    }));
    return line;
  }));
  if (!cut) return [table];
  note.textContent = "Таблица большая, показана только её начало. Чтобы увидеть всё, скачайте файл.";
  return [note, table];
}

/** Читает текст в UTF-8 или UTF-16, а если не вышло, в кодировке Windows. */
function decodeText(bytes) {
  if (bytes[0] === 0xff && bytes[1] === 0xfe) return new TextDecoder("utf-16le").decode(bytes);
  if (bytes[0] === 0xfe && bytes[1] === 0xff) return new TextDecoder("utf-16be").decode(bytes);
  try {
    return new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  } catch {
    return new TextDecoder("windows-1251").decode(bytes);
  }
}

function showText(bytes) {
  const text = decodeText(bytes);
  const node = document.createElement("pre");
  node.textContent = text.length > maxText ? text.slice(0, maxText) + "\n\n… Файл большой, показано только его начало." : text || "Файл пустой.";
  place(node);
}

function parseCsv(text) {
  const line = text.slice(0, 10000).split(/\r?\n/, 1)[0].replace(/"[^"]*"/g, "");
  const separator = [";", "\t", ","].reduce((best, mark) => line.split(mark).length > line.split(best).length ? mark : best);
  const rows = [];
  let row = [];
  let value = "";
  let quoted = false;
  const endRow = () => { row.push(value); rows.push(row); row = []; value = ""; };
  let index = 0;
  for (; index < text.length && rows.length < maxRows; index++) {
    const char = text[index];
    if (quoted) {
      if (char !== '"') value += char;
      else if (text[index + 1] === '"') { value += char; index++; }
      else quoted = false;
    } else if (char === '"' && !value) quoted = true;
    else if (char === separator) { row.push(value); value = ""; }
    else if (char === "\n") endRow();
    else if (char !== "\r") value += char;
  }
  if (rows.length < maxRows && (value || row.length)) endRow();
  return { rows, cut: index < text.length };
}

function showCsv(bytes) {
  showSheets([{ name: "", ...parseCsv(decodeText(bytes)) }]);
}

function stepFile(step) {
  if (!viewerFiles[viewerIndex + step]) return;
  viewerIndex += step;
  showFile();
}

el("viewer-prev").onclick = () => stepFile(-1);
el("viewer-next").onclick = () => stepFile(1);
el("viewer-in").onclick = () => setZoom(viewerZoom * 1.25);
el("viewer-out").onclick = () => setZoom(viewerZoom / 1.25);
el("viewer-close").onclick = () => viewer.close();
el("viewer-save").onclick = () => saveFile(viewerFiles[viewerIndex].filename, viewerBytes, viewer);
el("viewer-outside").onclick = async () => {
  const { error } = await request("open_attachment", { attachment: Number(viewerFiles[viewerIndex].id) });
  if (error) toast(error);
};
viewer.addEventListener("close", clearViewer);
// Щелчок мимо окна закрывает его.
viewer.addEventListener("click", event => { if (event.target === viewer) viewer.close(); });
viewer.addEventListener("keydown", event => {
  if (event.metaKey || event.ctrlKey || event.altKey || /^(VIDEO|AUDIO)$/.test(event.target.tagName)) return;
  const sideways = stage.scrollWidth > stage.clientWidth + 1;
  if (event.key === "ArrowLeft" && !sideways) stepFile(-1);
  else if (event.key === "ArrowRight" && !sideways) stepFile(1);
  else if (event.key === "+" || event.key === "=") setZoom(viewerZoom * 1.25);
  else if (event.key === "-") setZoom(viewerZoom / 1.25);
});
window.addEventListener("resize", () => applyZoom?.());
