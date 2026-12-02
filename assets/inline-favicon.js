// WebKit does not always publish page-icons for an inline PNG installed by a web app.
const head = document.head;
if (!head || globalThis.observedFaviconHead === head) return;
globalThis.observedFaviconHead = head;
const channel = globalThis.webkit.messageHandlers[handler];
let previous = null;
let published = false;

const prefix = 'data:image/png;base64,';
async function decodePixels(source) {
    const bytes = Uint8Array.from(atob(source.slice(prefix.length)), c => c.charCodeAt(0));
    const bitmap = await createImageBitmap(new Blob([bytes], {type: 'image/png'}), {
        resizeWidth: 32, resizeHeight: 32,
    });
    const canvas = document.createElement('canvas');
    canvas.width = canvas.height = 32;
    const ctx = canvas.getContext('2d');
    ctx.drawImage(bitmap, 0, 0, 32, 32);
    bitmap.close();
    return btoa(String.fromCharCode(...ctx.getImageData(0, 0, 32, 32).data));
}

async function update() {
    const link = Array.from(head.querySelectorAll('link[rel~="icon" i]')).at(-1);
    const href = link?.getAttribute('href') ?? '';
    const source = href.startsWith(prefix) && href.length <= 128 * 1024 ? href : '';
    if (source === previous) return;
    previous = source;
    if (source) {
        try {
            const pixels = await decodePixels(source);
            if (source !== previous) return;
            channel.postMessage([location.href, pixels]);
            published = true;
            return;
        } catch (error) {
            console.debug('Cannot decode inline favicon:', error.name);
        }
    }
    if (source === previous && published) {
        channel.postMessage([location.href, null]);
        published = false;
    }
}
new MutationObserver(update).observe(head, {
    childList: true, subtree: true, attributes: true, attributeFilter: ['rel', 'href'],
});
update();
