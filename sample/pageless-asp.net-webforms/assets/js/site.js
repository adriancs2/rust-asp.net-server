document.addEventListener("DOMContentLoaded", () => {
    const search = document.querySelector("#stories [type=search]");
    let timer,
        version = 0;

    if (search)
        search.oninput = () => {
            const current = ++version;
            clearTimeout(timer);
            timer = setTimeout(async () => {
                const grid = document.querySelector(".grid");
                try {
                    const response = await fetch("/journalapi", {
                        method: "POST",
                        body: new URLSearchParams({ q: search.value }),
                    });
                    if (!response.ok) throw Error();
                    const html = await response.text();
                    if (current === version) grid.innerHTML = html;
                } catch {
                    grid.textContent = "Search failed. Please retry.";
                }
            }, 180);
        };

    for (const form of document.querySelectorAll("form")) {
        form.onsubmit = async (event) => {
            event.preventDefault();
            const button = event.submitter;
            if (!button || form.dataset.busy) return;
            if (button.value === "delete" && !confirm("Permanently delete this story?")) return;
            if (button.value === "deleteuser" && !confirm("Permanently delete this user?")) return;
            form.dataset.busy = "1";
            const data = new FormData(form);
            data.set("action", button.value);
            const editor = form.querySelector(".prose");
            if (editor) data.set("rich", new XMLSerializer().serializeToString(editor));
            const output = form.querySelector("output");
            try {
                const result = await (
                    await fetch("/adminapi", {
                        method: "POST",
                        headers: { "X-Editor": "1" },
                        body: data,
                    })
                ).json();
                if (result.success) location.assign(result.url);
                else if (output) output.textContent = result.message;
            } catch {
                if (output) output.textContent = "Request failed. Please retry.";
            } finally {
                delete form.dataset.busy;
            }
        };
    }
});
