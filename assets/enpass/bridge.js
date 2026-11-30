// Top-frame, isolated-world relay. The native handler is not in the page world.
"use strict";

{
  const REQUEST = "enpass-gui-webauthn-request";
  const CANCEL = "enpass-gui-webauthn-cancel";
  const REPLY = "enpass-gui-webauthn-reply";
  const enpass = window.webkit?.messageHandlers?.enpass;
  const postMessage = enpass?.postMessage?.bind(enpass);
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

  function validRequest(message) {
    const validIds = Array.isArray(message.allow_credentials)
      && message.allow_credentials.every((id) => typeof id === "string");
    const validTimeout = message.timeout === undefined
      || (Number.isFinite(message.timeout) && message.timeout >= 0);
    const textFields = [message.challenge, message.rp_id, message.user_verification];
    if (message.type !== "get" || !textFields.every((field) => typeof field === "string")) return false;
    return validIds && validTimeout;
  }

  function nativeRequest(message) {
    return {
      type: "get",
      id: message.id,
      challenge: message.challenge,
      rp_id: message.rp_id,
      allow_credentials: message.allow_credentials,
      user_verification: message.user_verification,
      timeout: message.timeout,
    };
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

  function onRequest(event) {
    const message = readMessage(event);
    if (!message || seenIds.has(message.id)) return;
    if (!validRequest(message)) return;
    seenIds.add(message.id);
    if (activeId !== null) {
      postReply(message.id, { type: "denied", message: "A passkey request is already pending." });
      return;
    }
    forwardRequest(nativeRequest(message));
  }

  async function onCancel(event) {
    const message = readMessage(event);
    if (message?.type !== "cancel" || activeId !== message.id) return;
    activeId = null;
    try {
      await postMessage({ type: "cancel", id: message.id });
    } catch (error) {
      console.warn("Could not cancel the Enpass passkey request:", error);
    }
  }

  document.addEventListener(REQUEST, onRequest);
  document.addEventListener(CANCEL, onCancel);
}
