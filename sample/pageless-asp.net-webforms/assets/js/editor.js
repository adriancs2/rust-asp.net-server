document.addEventListener("DOMContentLoaded", () => {
    const editor = document.querySelector("[contenteditable]"),
        dialog = document.querySelector("dialog");
    let range,
        mode,
        busy = false;

    function restore() {
        const selection = getSelection();
        if (
            selection.rangeCount &&
            editor.contains(selection.anchorNode) &&
            editor.contains(selection.focusNode)
        )
            range = selection.getRangeAt(0).cloneRange();
        editor.focus();
        if (!range || !editor.contains(range.commonAncestorContainer)) {
            range = document.createRange();
            range.selectNodeContents(editor);
            range.collapse(false);
        }
        selection.removeAllRanges();
        selection.addRange(range);
    }

    if (editor) {
        document.addEventListener("selectionchange", () => {
            const selection = getSelection();
            if (
                selection.rangeCount &&
                editor.contains(selection.anchorNode) &&
                editor.contains(selection.focusNode)
            ) {
                range = selection.getRangeAt(0).cloneRange();
                for (const button of document.querySelectorAll("[data-cmd]")) {
                    const command = button.dataset.cmd;
                    if (
                        [
                            "bold",
                            "italic",
                            "underline",
                            "insertOrderedList",
                            "insertUnorderedList",
                        ].includes(command)
                    )
                        button.setAttribute("aria-pressed", document.queryCommandState(command));
                }
            }
        });
        editor.onpaste = (event) => {
            event.preventDefault();
            document.execCommand("insertText", false, event.clipboardData.getData("text/plain"));
        };
        editor.ondrop = (event) => event.preventDefault();
        document.querySelector(".toolbar").onmousedown = (event) => event.preventDefault();
        editor.ondblclick = (event) => {
            if (event.target.tagName === "IMG") {
                const alt = prompt("Image description", event.target.alt);
                if (alt !== null) event.target.alt = alt;
            }
        };
    }

    function message(text) {
        const output =
            document.querySelector(".library output") || document.querySelector("form output");
        if (output) output.textContent = text;
    }

    async function request(action, values = {}) {
        const data = new FormData();
        data.set("action", action);
        data.set("picker", dialog ? "1" : "0");
        for (const [fieldName, fieldValue] of Object.entries(values))
            data.set(fieldName, fieldValue);
        const response = await fetch("/mediaapi", {
            method: "POST",
            headers: { "X-Editor": "1" },
            body: data,
        });
        if (response.status === 500 || response.status === 413)
            throw Error("Upload failed. Check the file size.");
        const result = await response.json();
        if (!result.success) throw Error(result.message);
        if (dialog) dialog.innerHTML = result.html;
        else document.querySelector(".library").outerHTML = result.html;
    }

    document.addEventListener("input", (event) => {
        if (!event.target.matches(".library input[type=search]")) return;
        for (const tile of document.querySelectorAll(".tile"))
            tile.hidden = !tile
                .querySelector("strong")
                .textContent.toLowerCase()
                .includes(event.target.value.toLowerCase());
    });

    document.addEventListener("change", async (event) => {
        if (!event.target.matches(".library input[type=file]") || busy) return;
        const files = Array.from(event.target.files),
            errors = [];
        busy = true;
        for (const file of files) {
            message("Uploading " + file.name + "…");
            try {
                if (file.size > 5242880) throw Error("Maximum size is 5 MB.");
                await request("upload", { file });
            } catch (error) {
                errors.push(file.name + " — " + error.message);
            }
        }
        event.target.value = "";
        busy = false;
        message(errors.join(" "));
    });

    document.addEventListener("click", async (event) => {
        const button = event.target.closest("[data-do],[data-cmd]");
        if (!button || busy) return;
        if (button.dataset.do === "insert" || button.dataset.do === "insertUrl") {
            const selection = getSelection();
            if (
                selection.rangeCount &&
                editor.contains(selection.anchorNode) &&
                editor.contains(selection.focusNode)
            )
                range = selection.getRangeAt(0).cloneRange();
        }
        const { cmd: command, value, do: action } = button.dataset;
        if (action === "insertUrl") {
            const imageUrl = prompt("Direct image URL (e.g. Unsplash or Pexels)", "https://");
            if (!imageUrl) return;
            if (!/^https?:\/\//i.test(imageUrl.trim())) {
                alert("Use an HTTP or HTTPS image URL.");
                return;
            }
            const alt = prompt("Image description (optional)", "") ?? "";
            restore();
            document.execCommand("insertImage", false, imageUrl.trim());
            for (const node of editor.querySelectorAll("img:not([alt])")) node.alt = alt;
            return;
        }
        if (command) {
            restore();
            let commandArgument = value;
            if (command === "createLink") {
                if (getSelection().isCollapsed) {
                    alert("Select the text to link first.");
                    return;
                }
                commandArgument = prompt("Link URL", "https://");
                if (!commandArgument) return;
                if (!/^https?:\/\//i.test(commandArgument)) {
                    alert("Use an HTTP or HTTPS URL.");
                    return;
                }
                restore();
            }
            document.execCommand(command, false, commandArgument);
            return;
        }
        const tile = button.closest(".tile"),
            key = tile?.dataset.key,
            image = tile?.querySelector("img");
        try {
            busy = true;
            if (action === "close") dialog.close();
            if (action === "cover" || action === "insert") {
                mode = action;
                await request("list");
                dialog.showModal();
            }

            if (action === "pick") {
                dialog.close();
                if (mode === "cover") {
                    const label = document.querySelector("#custom"),
                        radio = label.querySelector("input");
                    label.hidden = false;
                    label.querySelector("img")?.remove();
                    label.prepend(image.cloneNode());
                    radio.value = key;
                    radio.checked = true;
                } else {
                    restore();
                    document.execCommand("insertImage", false, "/image/" + key);
                    for (const node of editor.querySelectorAll("img:not([alt])"))
                        node.alt = image.alt;
                }
            }

            if (action === "rename") {
                const label = prompt("Image name", image.alt);
                if (label !== null) await request(action, { key, label });
            }
            if (action === "remove" && confirm("Delete " + image.alt + " permanently?"))
                await request(action, { key });
        } catch (error) {
            message(error.message);
        } finally {
            busy = false;
        }
    });
});
