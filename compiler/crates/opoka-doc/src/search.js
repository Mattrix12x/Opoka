const field = document.querySelector("nav input");
const found = document.querySelector(".found");
const list = document.querySelector("nav ul");
field.addEventListener("input", () => {
  const wanted = field.value.trim().toLowerCase();
  found.hidden = !wanted;
  list.hidden = Boolean(wanted);
  // The name itself counts more than the module it is in.
  const rank = ([path]) => {
    const name = path.toLowerCase().split(".").pop();
    if (name === wanted) return 0;
    if (name.startsWith(wanted)) return 1;
    if (name.includes(wanted)) return 2;
    return path.toLowerCase().includes(wanted) ? 3 : 9;
  };
  const best = ALL.map((x) => [rank(x), x]).filter((x) => x[0] < 9).sort((a, b) => a[0] - b[0] || a[1][0].length - b[1][0].length);
  found.replaceChildren(...best.slice(0, 40).map(([, [path, kind, href, about]]) => {
    const item = document.createElement("li");
    const link = item.appendChild(document.createElement("a"));
    const more = document.createElement("small");
    link.href = href;
    link.append(path, more);
    more.textContent = about ? kind + ": " + about : kind;
    return item;
  }));
});
document.addEventListener("keydown", (e) => {
  if (e.key === "/" && document.activeElement !== field) {
    e.preventDefault();
    field.focus();
  }
});
