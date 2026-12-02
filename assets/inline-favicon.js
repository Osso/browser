// WebKit does not always publish page icons from data URLs.
const head = document.head;
if (!head || globalThis.observedFaviconHead === head) return;
globalThis.observedFaviconHead = head;
const channel = globalThis.webkit.messageHandlers[handler];
let previous = null;
let published = false;

const rasterPrefix = /^data:(image\/(?:png|jpeg));base64,/;
const svgPrefix = 'data:image/svg+xml,';
const maxSourceLength = 128 * 1024;

async function loadIcon(source) {
    if (source.startsWith(svgPrefix)) {
        const image = new Image(32, 32);
        image.src = source;
        await image.decode();
        return image;
    }
    const [prefix, type] = rasterPrefix.exec(source);
    const bytes = Uint8Array.from(atob(source.slice(prefix.length)), c => c.charCodeAt(0));
    return createImageBitmap(new Blob([bytes], {type}), {
        resizeWidth: 32, resizeHeight: 32,
    });
}

async function decodePixels(source) {
    const image = await loadIcon(source);
    const canvas = document.createElement('canvas');
    canvas.width = canvas.height = 32;
    const ctx = canvas.getContext('2d');
    ctx.drawImage(image, 0, 0, 32, 32);
    if (image instanceof ImageBitmap) image.close();
    return btoa(String.fromCharCode(...ctx.getImageData(0, 0, 32, 32).data));
}

async function update() {
    const link = Array.from(head.querySelectorAll('link[rel~="icon" i]')).at(-1);
    const href = link?.getAttribute('href') ?? '';
    const supported = href.length <= maxSourceLength && (href.startsWith(svgPrefix) || rasterPrefix.test(href));
    const source = supported ? href : '';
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
