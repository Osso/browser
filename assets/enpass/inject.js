// Top-frame, main-world document-start script for Enpass passkey sign-in.
"use strict";

{
  const credentials = navigator.credentials;
  const enpass = window.webkit?.messageHandlers?.enpass;
  const originalGet = credentials?.get?.bind(credentials);
  const postMessage = enpass?.postMessage?.bind(enpass);
  let pendingId = null;
  let nextId = 0;

  function base64urlEncode(source) {
    const bytes = source instanceof ArrayBuffer
      ? new Uint8Array(source)
      : new Uint8Array(source.buffer, source.byteOffset, source.byteLength);
    let binary = "";
    for (const byte of bytes) binary += String.fromCharCode(byte);
    return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
  }

  function bufferOf(text) {
    const binary = atob(text.replace(/-/g, "+").replace(/_/g, "/"));
    return Uint8Array.from(binary, (char) => char.charCodeAt(0)).buffer;
  }

  function describeRequest(publicKey) {
    return {
      challenge: base64urlEncode(publicKey.challenge),
      rp_id: publicKey.rpId ?? location.hostname,
      allow_credentials: (publicKey.allowCredentials ?? []).map((credential) => base64urlEncode(credential.id)),
      user_verification: publicKey.userVerification ?? "preferred",
      timeout: publicKey.timeout,
    };
  }

  function abortReason(signal) {
    return signal.reason === undefined
      ? new DOMException("The passkey request was aborted.", "AbortError")
      : signal.reason;
  }

  // A synchronous transport exception must reject the promise like an async one.
  async function sendMessage(message) {
    return postMessage(message);
  }

  function sendCancellation(id) {
    sendMessage({ type: "cancel", id }).catch((error) => {
      console.warn("Could not cancel the Enpass passkey request:", error);
    });
  }

  function requestReply(id, request, signal) {
    return new Promise((resolve, reject) => {
      let timer;
      function finish(settle, value) {
        if (pendingId !== id) return false;
        pendingId = null;
        signal?.removeEventListener("abort", abort);
        clearTimeout(timer);
        settle(value);
        return true;
      }
      function cancel(reason) {
        if (finish(reject, reason)) sendCancellation(id);
      }
      function abort() {
        cancel(abortReason(signal));
      }
      pendingId = id;
      signal?.addEventListener("abort", abort, { once: true });
      if (request.timeout !== undefined) {
        timer = setTimeout(() => cancel(new DOMException("The passkey request timed out.", "AbortError")), request.timeout);
      }
      sendMessage({ type: "get", id, ...request }).then(
        (reply) => finish(resolve, reply),
        (error) => finish(reject, error),
      );
    });
  }

  function askEnpass(request, signal) {
    if (signal?.aborted) return Promise.reject(abortReason(signal));
    if (pendingId !== null) {
      return Promise.reject(new DOMException("A passkey request is already pending.", "NotAllowedError"));
    }
    const id = `${Date.now()}-${nextId++}`;
    return requestReply(id, request, signal);
  }

  function buildResponse(response) {
    const userHandle = response.userHandle === null ? null : bufferOf(response.userHandle);
    return Object.create(AuthenticatorAssertionResponse.prototype, {
      clientDataJSON: { value: bufferOf(response.clientDataJSON), enumerable: true },
      authenticatorData: { value: bufferOf(response.authenticatorData), enumerable: true },
      signature: { value: bufferOf(response.signature), enumerable: true },
      userHandle: { value: userHandle, enumerable: true },
    });
  }

  function normalizeReply(reply) {
    return {
      id: reply.credential_id,
      rawId: reply.credential_id,
      type: "public-key",
      authenticatorAttachment: "cross-platform",
      response: {
        clientDataJSON: reply.client_data_json,
        authenticatorData: reply.authenticator_data,
        signature: reply.signature,
        userHandle: reply.user_handle ?? null,
      },
      clientExtensionResults: {},
    };
  }

  function buildCredential(reply) {
    const json = normalizeReply(reply);
    const toJSON = () => ({ ...json, response: { ...json.response }, clientExtensionResults: {} });
    return Object.create(PublicKeyCredential.prototype, {
      id: { value: json.id, enumerable: true },
      rawId: { value: bufferOf(json.rawId), enumerable: true },
      type: { value: json.type, enumerable: true },
      authenticatorAttachment: { value: json.authenticatorAttachment, enumerable: true },
      response: { value: buildResponse(json.response), enumerable: true },
      getClientExtensionResults: { value: () => ({}), writable: true, configurable: true },
      toJSON: { value: toJSON, writable: true, configurable: true },
    });
  }

  function resolveReply(reply, options) {
    switch (reply?.type) {
      case "assertion":
        return buildCredential(reply);
      case "no_credential":
      case "unavailable":
      case "error":
        return originalGet(options);
      case "denied":
        throw new DOMException("The passkey request was denied in Enpass.", "NotAllowedError");
      default:
        throw new Error(`Unexpected Enpass passkey reply type: ${String(reply?.type)}`);
    }
  }

  async function get(options) {
    const handled = options?.publicKey && options.mediation !== "conditional";
    if (!handled) return originalGet(options);

    if (options.signal?.aborted) throw abortReason(options.signal);
    const reply = await askEnpass(describeRequest(options.publicKey), options.signal);
    if (options.signal?.aborted) throw abortReason(options.signal);
    return resolveReply(reply, options);
  }

  if (originalGet && postMessage) credentials.get = get;
}
