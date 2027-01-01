// The published book has a folder per version, next to a versions.json such as ["main", "0.4", "0.3"].
// With `just book` there is none, and so no version to pick.
(async () => {
    const book = new URL(path_to_root || "./", location.href);
    const site = new URL("../", book);
    const versions = await fetch(new URL("versions.json", site))
        .then((response) => (response.ok ? response.json() : []))
        .catch(() => []);
    const current = book.pathname.split("/").at(-2);
    if (!versions.includes(current)) return;

    const select = document.createElement("select");
    select.id = "version";
    select.title = "Version of Paned";
    select.setAttribute("aria-label", select.title);
    for (const version of versions) {
        select.add(new Option(version === "main" ? "main (unreleased)" : version, version));
    }
    select.value = current;
    select.addEventListener("change", async () => {
        const first = new URL(`${select.value}/`, site);
        const same = new URL(location.pathname.slice(book.pathname.length), first);
        const found = await fetch(same, { method: "HEAD" }).then((response) => response.ok, () => false);
        location.href = found ? same : first;
    });
    document.querySelector("#mdbook-menu-bar .right-buttons").prepend(select);

    const latest = versions.find((version) => version !== "main");
    if (!latest || current === latest) return;
    const banner = document.createElement("p");
    banner.id = "other-version";
    const link = document.createElement("a");
    link.href = new URL(`${latest}/`, site);
    link.textContent = latest;
    const what = current === "main" ? "what is not released yet" : `Paned ${current}`;
    banner.append(`This is the guide for ${what}. The latest release is `, link, ".");
    document.querySelector("#mdbook-content main").prepend(banner);
})();
