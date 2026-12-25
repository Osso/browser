// Isolated-world relay. The native handler is not in the page world.
"use strict";

{
  const REQUEST = "enpass-gui-webauthn-request";
  const CANCEL = "enpass-gui-webauthn-cancel";
  const REPLY = "enpass-gui-webauthn-reply";
  const enpass = window.webkit?.messageHandlers?.enpass;
  const postMessage = enpass?.postMessage?.bind(enpass);
  const MIN_CHALLENGE_BYTES = 16;
  const MAX_CHALLENGE_BYTES = 4096;
  const MAX_BUFFER_BYTES = 1024;
  const MAX_CREDENTIALS = 64;
  const MAX_RP_ID_LENGTH = 253;
  const MAX_MESSAGE_BYTES = 64 * 1024;
  const MAX_SEEN_IDS = 64;
  const seenIds = new Set();
  let activeId = null;

  function readMessage(event) {
    if (event.target !== document || typeof event.detail !== "string") return null;
    try {
      const message = JSON.parse(event.detail);
      const validId = typeof message?.id === "string" && message.id.length > 0;
      return validId ? message : null;
    } catch {
      return null;
    }
  }

  function credentialIds(message) {
    return message.type === "create" ? message.exclude_credentials : message.allow_credentials;
  }

  function validRequest(message) {
    if (message.type !== "get" && message.type !== "create") return false;
    const ids = credentialIds(message);
    const text = [message.challenge, message.rp_id, message.user_verification];
    if (message.type === "create") {
      text.push(message.rp_name, message.user_id, message.user_name, message.user_display_name, message.resident_key);
    }
    const validTimeout = message.timeout === undefined
      || (Number.isFinite(message.timeout) && message.timeout >= 0);
    const validAppId = message.app_id === undefined || typeof message.app_id === "string";
    return validTimeout && validAppId && text.every((value) => typeof value === "string")
      && Array.isArray(ids) && ids.every((id) => typeof id === "string");
  }

  function boundedBase64url(text, minBytes = 0, maxBytes = MAX_BUFFER_BYTES) {
    const byteLength = Math.floor(text.length * 3 / 4);
    if (byteLength < minBytes || byteLength > maxBytes) return false;
    return text.length % 4 !== 1 && !/[^A-Za-z0-9_-]/.test(text);
  }

  function withinBounds(request) {
    const { page } = request;
    if (!boundedBase64url(page.challenge, MIN_CHALLENGE_BYTES, MAX_CHALLENGE_BYTES)) return false;
    if (page.type === "create" && !boundedBase64url(page.user_id, 1, 64)) return false;
    const ids = credentialIds(page);
    if (ids.length > MAX_CREDENTIALS || !ids.every((id) => boundedBase64url(id, 1))) return false;
    if (page.rp_id.length > MAX_RP_ID_LENGTH) return false;
    const serialized = JSON.stringify(request);
    return new TextEncoder().encode(serialized).byteLength <= MAX_MESSAGE_BYTES;
  }

  function rememberId(id) {
    seenIds.add(id);
    if (seenIds.size > MAX_SEEN_IDS) seenIds.delete(seenIds.values().next().value);
  }

  function nativeRequest(message) {
    const { type, id, challenge, rp_id, user_verification, app_id, timeout } = message;
    const page = { type, document_origin: self.origin, challenge, rp_id, user_verification, app_id, timeout };
    if (type === "create") {
      const { rp_name, user_id, user_name, user_display_name, exclude_credentials, attachment, resident_key } = message;
      Object.assign(page, { rp_name, user_id, user_name, user_display_name, exclude_credentials, attachment, resident_key });
    } else {
      page.allow_credentials = message.allow_credentials;
    }
    return { type: "passkey", id, conditional: type === "get" && message.conditional === true, page };
  }

  function postReply(id, reply) {
    const detail = JSON.stringify({ id, reply });
    document.dispatchEvent(new CustomEvent(REPLY, { detail }));
  }

  async function forwardRequest(request) {
    activeId = request.id;
    let reply;
    try {
      reply = await postMessage(request);
    } catch (error) {
      reply = { type: "unavailable", message: String(error) };
    }
    if (activeId !== request.id) return;
    activeId = null;
    postReply(request.id, reply);
  }

  async function probePlatform(id) {
    try {
      postReply(id, await postMessage({ type: "capabilities", document_origin: self.origin }));
    } catch {
      postReply(id, { type: "capabilities", platform: false });
    }
  }

  function onRequest(event) {
    const message = readMessage(event);
    if (!message) return;
    if (message.id === activeId || seenIds.has(message.id)) return;
    if (message.type === "capabilities") {
      probePlatform(message.id);
      return;
    }
    if (!validRequest(message)) return;
    const request = nativeRequest(message);
    if (!withinBounds(request)) {
      postReply(message.id, { type: "not_allowed" });
      return;
    }
    rememberId(message.id);
    if (activeId !== null) {
      postReply(message.id, { type: "denied", message: "A passkey request is already pending." });
      return;
    }
    forwardRequest(request);
  }

  async function cancelActive() {
    const id = activeId;
    activeId = null;
    try {
      await postMessage({ type: "cancel", id });
    } catch (error) {
      console.warn("Could not cancel the Enpass passkey request:", error);
    }
  }

  function onCancel(event) {
    const message = readMessage(event);
    if (message?.type === "cancel" && activeId === message.id) cancelActive();
  }

  // The native side sees only top-level navigations, not a removed or navigated frame.
  function onPageHide() {
    if (activeId !== null) cancelActive();
  }

  document.addEventListener(REQUEST, onRequest);
  document.addEventListener(CANCEL, onCancel);
  self.addEventListener("pagehide", onPageHide);
}
