// Top-frame, isolated-world relay. The native handler is not in the page world.
"use strict";

{
  const REQUEST = "enpass-gui-webauthn-request";
  const CANCEL = "enpass-gui-webauthn-cancel";
  const REPLY = "enpass-gui-webauthn-reply";
  const enpass = window.webkit?.messageHandlers?.enpass;
  const postMessage = enpass?.postMessage?.bind(enpass);
  const MIN_CHALLENGE_BYTES = 16;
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

  function validRequest(message) {
    const validIds = Array.isArray(message.allow_credentials)
      && message.allow_credentials.every((id) => typeof id === "string");
    const validTimeout = message.timeout === undefined
      || (Number.isFinite(message.timeout) && message.timeout >= 0);
    const textFields = [message.challenge, message.rp_id, message.user_verification];
    if (message.type !== "get" || !textFields.every((field) => typeof field === "string")) return false;
    return validIds && validTimeout;
  }

  function boundedBase64url(text, minBytes = 0) {
    const byteLength = Math.floor(text.length * 3 / 4);
    if (byteLength < minBytes || byteLength > MAX_BUFFER_BYTES) return false;
    return text.length % 4 !== 1 && !/[^A-Za-z0-9_-]/.test(text);
  }

  function withinBounds(request) {
    if (!boundedBase64url(request.challenge, MIN_CHALLENGE_BYTES)) return false;
    if (request.allow_credentials.length > MAX_CREDENTIALS) return false;
    if (!request.allow_credentials.every((id) => boundedBase64url(id))) return false;
    if (request.rp_id.length > MAX_RP_ID_LENGTH) return false;
    const serialized = JSON.stringify(request);
    return new TextEncoder().encode(serialized).byteLength <= MAX_MESSAGE_BYTES;
  }

  function rememberId(id) {
    seenIds.add(id);
    if (seenIds.size > MAX_SEEN_IDS) seenIds.delete(seenIds.values().next().value);
  }

  function nativeRequest(message) {
    return {
      type: "get",
      id: message.id,
      document_origin: self.origin,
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
    if (!message) return;
    if (message.id === activeId || seenIds.has(message.id)) return;
    if (!validRequest(message)) { traceStage('invalid-shape'); return; }
    const request = nativeRequest(message);
    if (!withinBounds(request)) {
      if (!boundedBase64url(request.challenge, MIN_CHALLENGE_BYTES)) {
        const size = Math.floor(request.challenge.length * 3 / 4);
        const range = size === 0 ? 'empty' : size < MIN_CHALLENGE_BYTES ? 'short' : size <= MAX_BUFFER_BYTES ? 'encoding' : size <= 4096 ? 'over-1k' : 'over-4k';
        traceStage(`challenge-${range}`);
      }
      else if (request.allow_credentials.length > MAX_CREDENTIALS) traceStage('list-bound');
      else traceStage('other-bound');
      postReply(message.id, { type: "not_allowed" });
      return;
    }
    rememberId(message.id);
    if (activeId !== null) {
      postReply(message.id, { type: "denied", message: "A passkey request is already pending." });
      return;
    }
    traceStage('relay-forward');
    forwardRequest(request);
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

  let traceStage = () => {};
  if (self.origin === 'https://accounts.google.com') {
    const stages = new Set(['installed', 'json-parser', 'no-json-parser', 'capabilities', 'no-capabilities', 'explicit', 'conditional', 'other-get', 'parser-error', 'capabilities-error', 'page-error', 'describe-error', 'aborted', 'encoded', 'invalid-shape', 'challenge-empty', 'challenge-short', 'challenge-encoding', 'challenge-over-1k', 'challenge-over-4k', 'list-bound', 'other-bound', 'relay-forward']);
    traceStage = stage => {
      if (stages.delete(stage)) void postMessage({type: 'trace', stage}).catch(() => console.debug('Passkey stage unavailable'));
    };
    document.addEventListener('enpass-passkey-stage', event => {
      if (event.target === document) traceStage(event.detail);
    });
  }
  document.addEventListener(REQUEST, onRequest);
  document.addEventListener(CANCEL, onCancel);
}
