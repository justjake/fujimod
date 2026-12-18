/** Offline viewer for the shooting-menu strings extracted by preview_xa3_menu.py. */

interface Catalog {
  resources: { index: number | null; resource_id: number }[];
  languages: Record<string, { text: string }[]>;
  nd1_glyphs: Record<string, number[]>;
  overrides?: Record<string, Record<string, string>>;
}

const catalog = JSON.parse(
  document.getElementById("menu-data")?.textContent ?? "{}",
) as Catalog;
const language = document.getElementById("language") as HTMLSelectElement;
const title = document.getElementById("menu-title") as HTMLHeadingElement;
const titleButton = document.getElementById("select-title") as HTMLButtonElement;
const items = document.getElementById("menu-items") as HTMLUListElement;
const editorHeading = document.getElementById("editor-heading") as HTMLHeadingElement;
const identity = document.getElementById("resource-id") as HTMLParagraphElement;
const original = document.getElementById("original") as HTMLParagraphElement;
const replacement = document.getElementById("replacement") as HTMLTextAreaElement;
const glyphStatus = document.getElementById("glyph-status") as HTMLParagraphElement;
const restore = document.getElementById("restore") as HTMLButtonElement;
const exportButton = document.getElementById("export") as HTMLButtonElement;

const glyphs = Object.fromEntries(
  Object.entries(catalog.nd1_glyphs).map(([code, points]) => [code, new Set(points)]),
) as Record<string, Set<number>>;
const edits = new Map<string, string>();
for (const [languageCode, labels] of Object.entries(catalog.overrides ?? {})) {
  for (const [resource, text] of Object.entries(labels)) {
    edits.set(`${languageCode}:${resource}`, text);
  }
}

const languageNames: Record<string, string> = {
  CHS: "简体中文",
  CHT: "繁體中文",
  ENG: "English",
  FRA: "Français",
  JPN: "日本語",
  DEU: "Deutsch",
  ESP: "Español",
  KOR: "한국어",
};

let selected = 0;

function resourceCode(index: number): string {
  return `0x${catalog.resources[index]!.resource_id.toString(16).toUpperCase().padStart(4, "0")}`;
}

function originalText(index: number): string {
  return catalog.languages[language.value]![index]!.text;
}

function editKey(index: number): string {
  return `${language.value}:${resourceCode(index)}`;
}

function previewText(index: number): string {
  return edits.get(editKey(index)) ?? originalText(index);
}

function repaint(): void {
  title.textContent = previewText(0)!;
  titleButton.setAttribute("aria-pressed", String(selected === 0));
  for (const button of items.querySelectorAll("button")) {
    const index = Number((button as HTMLButtonElement).dataset.resource);
    button.textContent = previewText(index) || "Icon only / blank";
    button.setAttribute("aria-pressed", String(selected === index));
  }
  restore.disabled = !edits.has(editKey(selected));
  exportButton.disabled = edits.size === 0;

  const missing = new Set<string>();
  for (const character of replacement.value) {
    if (character === "\n" || character === "\r") continue;
    const point = character.codePointAt(0)!;
    if (!glyphs[language.value]!.has(point)) {
      missing.add(`U+${point.toString(16).toUpperCase().padStart(4, "0")}`);
    }
  }
  const unlisted = [...missing].slice(0, 12).join("、");
  const more = missing.size > 12 ? ` and ${missing.size - 12} more` : "";
  if (missing.size) {
    glyphStatus.textContent = `The current ND1 glyph table does not include ${unlisted}${more}. The camera may find these characters in another font; actual rendering is unverified.`;
  } else {
    glyphStatus.textContent = replacement.value.trim()
      ? "Every character is present in this language's ND1 glyph table."
      : "";
  }
}

function select(index: number): void {
  selected = index;
  editorHeading.textContent = index === 0 ? "Edit title" : "Edit menu item";
  identity.textContent = resourceCode(index);
  original.textContent = originalText(index) || "Camera icon characters only";
  replacement.value = previewText(index);
  repaint();
}

for (const code of Object.keys(catalog.languages)) {
  language.add(new Option(languageNames[code] ?? code, code));
}
language.value = "CHS";
for (let index = 1; index < catalog.resources.length; index++) {
  const item = document.createElement("li");
  const button = document.createElement("button");
  button.type = "button";
  button.dir = "auto";
  button.dataset.resource = String(index);
  button.addEventListener("click", () => select(index));
  item.append(button);
  items.append(item);
}

language.addEventListener("change", () => select(selected));
titleButton.addEventListener("click", () => select(0));
replacement.addEventListener("input", () => {
  const key = editKey(selected);
  if (replacement.value === originalText(selected)) edits.delete(key);
  else edits.set(key, replacement.value);
  repaint();
});
restore.addEventListener("click", () => {
  edits.delete(editKey(selected));
  select(selected);
  replacement.focus();
});
exportButton.addEventListener("click", () => {
  const byLanguage: Record<string, Record<string, string>> = {};
  for (const [key, text] of edits) {
    const [code, resource] = key.split(":");
    ((byLanguage[code] ??= {})[resource] = text);
  }
  const file = new Blob([`${JSON.stringify(byLanguage, null, 2)}\n`], {
    type: "application/json",
  });
  const link = document.createElement("a");
  link.href = URL.createObjectURL(file);
  link.download = "xa3-menu-overrides.json";
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 1000);
});
select(0);
