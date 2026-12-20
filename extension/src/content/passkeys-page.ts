/**
 * Passkeys, in the PAGE's world: replaces `navigator.credentials` so the
 * OpenPtl can answer. It is the only code of ours the page can reach.
 *
 * There is no secret here and nothing that comes out of here is trusted:
 * the page could post the same messages on its own. The origin is checked
 * in the background and in the application. When in doubt, or with no
 * answer, the browser handles it.
 */

interface Answer {
  id: string;
  client_data: string;
  authenticator_data: string;
  attestation?: string;
  public_key?: string;
  algorithm?: number;
  signature?: string;
  account?: string;
}

export function installPasskeyBridge(): void {
  const container = globalThis.CredentialsContainer?.prototype;
  const Credential = globalThis.PublicKeyCredential;
  if (!container || !Credential || !isSecureContext) return;

  const native = { create: container.create, get: container.get };
  const ES256 = -7;
  /** No sign from the other side within this: the extension is gone. */
  const ACK_MS = 1000;

  const toText = (source: BufferSource): string => {
    const bytes = ArrayBuffer.isView(source)
      ? new Uint8Array(source.buffer, source.byteOffset, source.byteLength)
      : new Uint8Array(source);
    let binary = "";
    for (const byte of bytes) binary += String.fromCharCode(byte);
    return btoa(binary).replaceAll("+", "-").replaceAll("/", "_").replaceAll("=", "");
  };

  const toBuffer = (text: string): ArrayBuffer =>
    Uint8Array.from(atob(text.replaceAll("-", "+").replaceAll("_", "/")), (char) =>
      char.charCodeAt(0),
    ).buffer as ArrayBuffer;

  const ids = (list?: PublicKeyCredentialDescriptor[]): string[] =>
    (list ?? []).map(({ id }) => toText(id));

  /** `null` means "let the browser sort it out". */
  function ask(
    request: string,
    data: unknown,
    signal?: AbortSignal | null,
  ): Promise<Answer | null> {
    return new Promise((resolve, reject) => {
      const { port1, port2 } = new MessageChannel();
      const finish = (action: (value: never) => void, value: unknown): void => {
        clearTimeout(silence);
        signal?.removeEventListener("abort", abort);
        port1.close();
        (action as (value: unknown) => void)(value);
      };
      const abort = (): void => {
        port1.postMessage("cancel");
        finish(reject as (value: never) => void, signal?.reason);
      };
      // The extension answers "received" first; silence means it is not
      // installed, and the page must not wait on us to find that out.
      const silence = setTimeout(() => finish(resolve as (value: never) => void, null), ACK_MS);
      signal?.addEventListener("abort", abort);

      port1.onmessage = ({ data }: MessageEvent) => {
        if (data === "received") return clearTimeout(silence);
        if (data?.error) {
          return finish(
            reject as (value: never) => void,
            new DOMException(data.message, data.error),
          );
        }
        finish(resolve as (value: never) => void, data);
      };
      postMessage({ openptl: request, data }, location.origin, [port2]);
    });
  }

  /**
   * An object that passes for native: same prototype, values on top.
   *
   * Sites check `instanceof` and read properties off the prototype chain;
   * a plain object would be rejected by code that has nothing to do with
   * security, and the login would simply fail.
   */
  function dress<T>(type: { prototype: object }, values: Record<string, unknown>): T {
    const properties = Object.entries(values).map(([name, value]) => [
      name,
      { value, enumerable: true },
    ]);
    return Object.create(type.prototype, Object.fromEntries(properties)) as T;
  }

  function credential(
    id: string,
    response: unknown,
    extensions: Record<string, unknown>,
    responseJson: unknown,
  ): PublicKeyCredential {
    return dress<PublicKeyCredential>(Credential, {
      id,
      rawId: toBuffer(id),
      type: "public-key",
      authenticatorAttachment: "platform",
      response,
      getClientExtensionResults: () => extensions,
      toJSON: () => ({
        id,
        rawId: id,
        type: "public-key",
        authenticatorAttachment: "platform",
        response: responseJson,
        clientExtensionResults: extensions,
      }),
    });
  }

  function created(answer: Answer, wantsProps: unknown): PublicKeyCredential {
    const transports = ["internal", "hybrid"];
    const response = dress<AuthenticatorAttestationResponse>(AuthenticatorAttestationResponse, {
      clientDataJSON: toBuffer(answer.client_data),
      attestationObject: toBuffer(answer.attestation ?? ""),
      getAuthenticatorData: () => toBuffer(answer.authenticator_data),
      getPublicKey: () => toBuffer(answer.public_key ?? ""),
      getPublicKeyAlgorithm: () => answer.algorithm,
      getTransports: () => [...transports],
    });
    return credential(answer.id, response, wantsProps ? { credProps: { rk: true } } : {}, {
      clientDataJSON: answer.client_data,
      attestationObject: answer.attestation,
      authenticatorData: answer.authenticator_data,
      publicKey: answer.public_key,
      publicKeyAlgorithm: answer.algorithm,
      transports,
    });
  }

  function used(answer: Answer): PublicKeyCredential {
    const response = dress<AuthenticatorAssertionResponse>(AuthenticatorAssertionResponse, {
      clientDataJSON: toBuffer(answer.client_data),
      authenticatorData: toBuffer(answer.authenticator_data),
      signature: toBuffer(answer.signature ?? ""),
      userHandle: toBuffer(answer.account ?? ""),
    });
    return credential(answer.id, response, {}, {
      clientDataJSON: answer.client_data,
      authenticatorData: answer.authenticator_data,
      signature: answer.signature,
      userHandle: answer.account,
    });
  }

  /** Is the request ours to take? A USB security key, for instance, is not. */
  function canCreate(options: CredentialCreationOptions): boolean {
    const key = options.publicKey!;
    const accepted = key.pubKeyCredParams ?? [];
    // `mediation` is valid on a creation request but missing from the type
    // bundle; reading it off a wider type is honest about that.
    const mediation = (options as { mediation?: string }).mediation;
    return (
      mediation !== "conditional" &&
      key.authenticatorSelection?.authenticatorAttachment !== "cross-platform" &&
      (!accepted.length || accepted.some(({ alg }) => alg === ES256))
    );
  }

  async function create(
    this: CredentialsContainer,
    options?: CredentialCreationOptions,
  ): Promise<Credential | null> {
    const key = options?.publicKey;
    if (!key || !canCreate(options!)) return native.create.call(this, options);
    options!.signal?.throwIfAborted();

    const answer = await ask(
      "create",
      {
        domain: key.rp?.id ?? null,
        site_name: String(key.rp?.name ?? ""),
        account: toText(key.user.id),
        username: String(key.user.name ?? ""),
        display_name: String(key.user.displayName ?? ""),
        challenge: toText(key.challenge),
        excluded: ids(key.excludeCredentials),
        verify: key.authenticatorSelection?.userVerification === "required",
      },
      options!.signal,
    );
    return answer
      ? created(answer, key.extensions?.credProps)
      : native.create.call(this, options);
  }

  async function get(
    this: CredentialsContainer,
    options?: CredentialRequestOptions,
  ): Promise<Credential | null> {
    const key = options?.publicKey;
    if (!key) return native.get.call(this, options);
    options!.signal?.throwIfAborted();

    const request = {
      domain: key.rpId ?? null,
      challenge: toText(key.challenge),
      allowed: ids(key.allowCredentials),
      verify: key.userVerification === "required",
    };

    if (options!.mediation !== "conditional") {
      const answer = await ask("sign_in", request, options!.signal);
      return answer ? used(answer) : native.get.call(this, options);
    }

    // A standing request for the field list: whichever the person picks
    // first wins, ours or the browser's.
    const stop = new AbortController();
    const signal = options!.signal
      ? AbortSignal.any([options!.signal, stop.signal])
      : stop.signal;
    const browser = native.get.call(this, { ...options, signal });
    const ours = ask("offer", request, signal).then((answer) =>
      answer ? used(answer) : browser,
    );
    try {
      return await Promise.race([browser, ours]);
    } finally {
      stop.abort();
      for (const loser of [browser, ours]) loser.catch(() => {});
    }
  }

  for (const [name, value] of Object.entries({ create, get })) {
    Object.defineProperty(container, name, {
      value,
      writable: true,
      enumerable: true,
      configurable: true,
    });
  }
  // Sites hide the option when the computer has no authenticator of its
  // own, and we are one.
  Credential.isUserVerifyingPlatformAuthenticatorAvailable = async () => true;
}

installPasskeyBridge();
