// Main-world document-start script for Halcyon passkeys, in frames whose ancestors all share their origin.
"use strict";

{
  const credentials = navigator.credentials;
  const originalGet = credentials?.get?.bind(credentials);
  const originalCreate = credentials?.create?.bind(credentials);
  const ES256 = -7;
  const REQUEST = "enpass-gui-webauthn-request";
  const CANCEL = "enpass-gui-webauthn-cancel";
  const REPLY = "enpass-gui-webauthn-reply";
  const dispatchEvent = document.dispatchEvent.bind(document);
  const addEventListener = document.addEventListener.bind(document);
  const removeEventListener = document.removeEventListener.bind(document);
  const Event = CustomEvent;
  const conditionalAvailable = window.isSecureContext === true && window.top === window;
  let pending = null;
  let nextId = 0;

  function bufferSourceBytes(source) {
    if (ArrayBuffer.isView(source)) {
      return new Uint8Array(source.buffer, source.byteOffset, source.byteLength);
    }
    if (typeof source?.byteLength !== "number") throw new TypeError("Expected a BufferSource.");
    return new Uint8Array(source);
  }

  function base64urlEncode(source) {
    const bytes = bufferSourceBytes(source);
    let binary = "";
    for (const byte of bytes) binary += String.fromCharCode(byte);
    return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
  }

  function bufferOf(text) {
    if (typeof text !== "string" || text.length % 4 === 1 || /[^\w-]/.test(text)) {
      throw new DOMException("Expected a base64url string.", "EncodingError");
    }
    const binary = atob(text.replace(/-/g, "+").replace(/_/g, "/"));
    return Uint8Array.from(binary, (char) => char.charCodeAt(0)).buffer;
  }

  function decodeDescriptor(descriptor) {
    return { ...descriptor, id: bufferOf(descriptor.id) };
  }

  function parseCreationOptionsFromJSON(options) {
    return {
      ...options,
      challenge: bufferOf(options.challenge),
      user: decodeDescriptor(options.user),
      excludeCredentials: (options.excludeCredentials ?? []).map(decodeDescriptor),
    };
  }

  function parseRequestOptionsFromJSON(options) {
    return {
      ...options,
      challenge: bufferOf(options.challenge),
      allowCredentials: (options.allowCredentials ?? []).map(decodeDescriptor),
    };
  }

  function encodeCredentialIds(descriptors = []) {
    return descriptors.map(({ id }) => base64urlEncode(id));
  }

  function describeGet(publicKey, conditional) {
    if (conditional && !conditionalAvailable) {
      throw new DOMException("Conditional mediation requires a secure top frame.", "NotAllowedError");
    }
    return {
      type: "get",
      challenge: base64urlEncode(publicKey.challenge),
      rp_id: publicKey.rpId ?? location.hostname,
      allow_credentials: encodeCredentialIds(publicKey.allowCredentials),
      user_verification: publicKey.userVerification ?? "preferred",
      app_id: publicKey.extensions?.appid,
      ...(conditional ? { conditional: true } : { timeout: publicKey.timeout }),
    };
  }

  function describeCreate(publicKey) {
    const { rp, user, pubKeyCredParams, authenticatorSelection: selection = {} } = publicKey;
    const supportsES256 = pubKeyCredParams?.some(({ type, alg }) => type === "public-key" && alg === ES256);
    if (!supportsES256) throw new DOMException("Passkey creation requires ES256.", "NotSupportedError");
    const attachment = selection.authenticatorAttachment ?? null;
    const residentKey = selection.residentKey ?? (selection.requireResidentKey ? "required" : "discouraged");
    if (![null, "platform", "cross-platform"].includes(attachment)) {
      throw new TypeError("Invalid authenticatorAttachment.");
    }
    if (!["required", "preferred", "discouraged"].includes(residentKey)) {
      throw new TypeError("Invalid residentKey.");
    }
    if (![rp.name, user.name, user.displayName].every((name) => typeof name === "string")) {
      throw new TypeError("Registration requires rp.name, user.name and user.displayName.");
    }
    return {
      type: "create",
      challenge: base64urlEncode(publicKey.challenge),
      rp_id: rp.id ?? location.hostname,
      rp_name: rp.name,
      user_id: base64urlEncode(user.id),
      user_name: user.name,
      user_display_name: user.displayName,
      exclude_credentials: encodeCredentialIds(publicKey.excludeCredentials),
      user_verification: selection.userVerification ?? "preferred",
      attachment,
      resident_key: residentKey,
      app_id: publicKey.extensions?.appidExclude,
      timeout: publicKey.timeout,
    };
  }

  function abortReason(signal) {
    return signal.reason === undefined
      ? new DOMException("The passkey request was aborted.", "AbortError")
      : signal.reason;
  }

  function sendEvent(type, message) {
    dispatchEvent(new Event(type, { detail: JSON.stringify(message) }));
  }

  function readReply(event, id) {
    if (event.target !== document || typeof event.detail !== "string") return null;
    try {
      const message = JSON.parse(event.detail);
      return message?.id === id ? message : null;
    } catch {
      return null;
    }
  }

  function sendRequest(request, signal) {
    const id = `${Date.now()}-${nextId++}`;
    return new Promise((resolve, reject) => {
      let timer;
      function cleanup() {
        if (pending?.id === id) pending = null;
        removeEventListener(REPLY, receive);
        signal?.removeEventListener("abort", abort);
        clearTimeout(timer);
      }
      function receive(event) {
        const message = readReply(event, id);
        if (!message) return;
        cleanup();
        resolve(message.reply);
      }
      function cancel(reason) {
        cleanup();
        reject(reason);
        sendEvent(CANCEL, { type: "cancel", id });
      }
      const abort = () => cancel(abortReason(signal));
      if (request.type !== "capabilities") pending = { id, conditional: request.conditional, cancel };
      addEventListener(REPLY, receive);
      signal?.addEventListener("abort", abort, { once: true });
      if (request.timeout !== undefined) {
        const timeout = () => cancel(new DOMException("The passkey request timed out.", "AbortError"));
        timer = setTimeout(timeout, request.timeout);
      }
      sendEvent(REQUEST, { id, ...request });
    });
  }

  function method(value) {
    return { value, writable: true, configurable: true };
  }

  function buildCredential(reply, response, serializeResponse, extensionResults = () => ({})) {
    const id = reply.credential_id;
    const type = "public-key";
    const authenticatorAttachment = reply.authenticator_attachment;
    const toJSON = () => ({
      id, rawId: id, type, authenticatorAttachment,
      response: serializeResponse(),
      clientExtensionResults: extensionResults(),
    });
    return Object.create(window.PublicKeyCredential.prototype, {
      id: { value: id, enumerable: true },
      rawId: { value: bufferOf(id), enumerable: true },
      type: { value: type, enumerable: true },
      authenticatorAttachment: { value: authenticatorAttachment, enumerable: true },
      response: { value: response, enumerable: true },
      getClientExtensionResults: method(extensionResults),
      toJSON: method(toJSON),
    });
  }

  function buildAssertion(reply, extensions) {
    const json = {
      clientDataJSON: reply.client_data_json,
      authenticatorData: reply.authenticator_data,
      signature: reply.signature,
      userHandle: reply.user_handle ?? null,
    };
    const userHandle = json.userHandle === null ? null : bufferOf(json.userHandle);
    const response = Object.create(window.AuthenticatorAssertionResponse.prototype, {
      clientDataJSON: { value: bufferOf(json.clientDataJSON), enumerable: true },
      authenticatorData: { value: bufferOf(json.authenticatorData), enumerable: true },
      signature: { value: bufferOf(json.signature), enumerable: true },
      userHandle: { value: userHandle, enumerable: true },
    });
    const extensionResults = () => extensions?.appid === undefined ? {} : { appid: reply.app_id === true };
    return buildCredential(reply, response, () => ({ ...json }), extensionResults);
  }

  function buildAttestation(reply, extensions) {
    const json = {
      clientDataJSON: reply.client_data_json,
      attestationObject: reply.attestation_object,
      authenticatorData: reply.authenticator_data,
      publicKey: reply.public_key,
      publicKeyAlgorithm: ES256,
    };
    const getTransports = () => [reply.authenticator_attachment === "platform" ? "internal" : "usb"];
    const response = Object.create(window.AuthenticatorAttestationResponse.prototype, {
      clientDataJSON: { value: bufferOf(json.clientDataJSON), enumerable: true },
      attestationObject: { value: bufferOf(json.attestationObject), enumerable: true },
      getTransports: method(getTransports),
      getAuthenticatorData: method(() => bufferOf(json.authenticatorData)),
      getPublicKey: method(() => bufferOf(json.publicKey)),
      getPublicKeyAlgorithm: method(() => ES256),
    });
    const serializeResponse = () => ({ ...json, transports: getTransports() });
    const extensionResults = () => ({
      ...(extensions?.credProps ? { credProps: { rk: reply.resident_key } } : {}),
      ...(extensions?.appidExclude === undefined ? {} : { appidExclude: true }),
    });
    return buildCredential(reply, response, serializeResponse, extensionResults);
  }

  function resolveReply(reply, isCreate, extensions) {
    if (isCreate && reply?.type === "attestation") return buildAttestation(reply, extensions);
    if (!isCreate && reply?.type === "assertion") return buildAssertion(reply, extensions);
    if (isCreate && reply?.type === "excluded") {
      throw new DOMException("The passkey is already registered.", "InvalidStateError");
    }
    switch (reply?.type) {
      case "no_credential":
      case "unavailable":
      case "error":
      case "denied":
      case "not_allowed":
      case "cancelled":
        throw new DOMException("The passkey request was not allowed.", "NotAllowedError");
      default:
        throw new Error(`Unexpected Enpass passkey reply type: ${String(reply?.type)}`);
    }
  }

  async function requestPasskey(options, isCreate) {
    const { publicKey, signal } = options;
    if (signal?.aborted) throw abortReason(signal);
    const request = isCreate
      ? describeCreate(publicKey)
      : describeGet(publicKey, options.mediation === "conditional");
    if (pending?.conditional && !request.conditional) {
      pending.cancel(new DOMException("An explicit request replaced conditional mediation.", "AbortError"));
    }
    if (pending) throw new DOMException("A passkey request is already pending.", "NotAllowedError");
    if (signal?.aborted) throw abortReason(signal);
    const reply = await sendRequest(request, signal);
    if (signal?.aborted) throw abortReason(signal);
    return resolveReply(reply, isCreate, publicKey.extensions);
  }

  function delegate(original, options) {
    if (original) return original(options);
    throw new DOMException("No native credential API is available.", "NotAllowedError");
  }

  async function get(options) {
    if (options?.publicKey === undefined) return delegate(originalGet, options);
    return requestPasskey(options, false);
  }

  async function create(options) {
    if (options?.publicKey === undefined) return delegate(originalCreate, options);
    return requestPasskey(options, true);
  }

  async function isUserVerifyingPlatformAuthenticatorAvailable() {
    const reply = await sendRequest({ type: "capabilities" });
    return reply?.type === "capabilities" && reply.platform === true;
  }

  function installCredentialAPI() {
    window.PublicKeyCredential ??= class PublicKeyCredential {};
    window.AuthenticatorAssertionResponse ??= class AuthenticatorAssertionResponse {};
    window.AuthenticatorAttestationResponse ??= class AuthenticatorAttestationResponse {};
    const api = window.PublicKeyCredential;
    api.isUserVerifyingPlatformAuthenticatorAvailable = isUserVerifyingPlatformAuthenticatorAvailable;
    api.isConditionalMediationAvailable = async () => conditionalAvailable;
    api.parseCreationOptionsFromJSON ??= parseCreationOptionsFromJSON;
    api.parseRequestOptionsFromJSON ??= parseRequestOptionsFromJSON;
    if (credentials) {
      credentials.get = get;
      credentials.create = create;
    } else {
      Object.defineProperty(navigator, "credentials", { value: { get, create }, configurable: true });
    }
  }

  function sharesOriginWithAncestors() {
    try {
      for (let frame = window; frame !== frame.parent; frame = frame.parent) {
        if (frame.parent.origin !== window.origin) return false;
      }
      return true;
    } catch {
      return false;
    }
  }

  if (sharesOriginWithAncestors()) installCredentialAPI();
}
