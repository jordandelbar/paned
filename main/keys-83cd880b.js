// The pages are written with helix's keys. This adds a switch that shows the ones of another mode.
(() => {
    const OTHER = {
        vim: { "] g": "] c", "[ g": "[ c", "g r": "g r r" },
        plain: {
            "] g": "alt-.", "[ g": "alt-,", "g r": "alt-shift-f12", "g d": "f12",
            "g space": "alt-enter", "space /": "alt-p", ":w": "ctrl-s", ":q": "ctrl-q",
        },
    };
    const name = (key, mode) =>
        OTHER[mode]?.[key] ?? (mode === "plain" ? key.replace(/^space (?=\S$)/, "alt-").replace(/^:/, "ctrl-g ") : key);

    const codes = [...document.querySelectorAll("main :not(pre) > code")];
    const keys = codes.map((code) => [code, code.textContent]);
    const diagrams = document.querySelectorAll('main img[src$="loop.svg"]');

    const select = document.createElement("select");
    select.id = "keys";
    select.title = "Which keys to show";
    select.setAttribute("aria-label", select.title);
    select.add(new Option("Helix keys", "helix"));
    select.add(new Option("Vim keys", "vim"));
    select.add(new Option("Plain keys", "plain"));

    const show = () => {
        document.documentElement.dataset.keys = select.value;
        for (const [code, key] of keys) code.textContent = name(key, select.value);
        for (const image of diagrams) {
            image.src = image.src.split("#")[0] + (select.value === "plain" ? "#plain" : "");
        }
    };
    // Storage can be blocked, and then the choice only lasts for the page.
    try {
        const saved = localStorage.getItem("paned-keys");
        if (saved in { vim: 1, plain: 1 }) select.value = saved;
    } catch {}
    select.addEventListener("change", () => {
        try {
            localStorage.setItem("paned-keys", select.value);
        } catch {}
        show();
    });
    document.querySelector("#mdbook-menu-bar .left-buttons").append(select);
    show();
})();
