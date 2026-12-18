// Chaves de acesso, no mundo da página: troca `navigator.credentials` para o
// OpenPtl poder responder. É o único código nosso que a página alcança.
//
// Não há segredo aqui nem confiança no que sai daqui: a página poderia mandar
// as mesmas mensagens por conta própria. O endereço é conferido no fundo e no
// aplicativo. Na dúvida, ou sem resposta, quem atende é o navegador.

(() => {
  const container = globalThis.CredentialsContainer?.prototype;
  const Credential = globalThis.PublicKeyCredential;
  if (!container || !Credential || !isSecureContext) return;

  const native = { create: container.create, get: container.get };
  const ES256 = -7;
  /** Sem sinal do outro lado neste prazo, a extensão não está mais aí. */
  const ACK_MS = 1000;

  const toText = (source) => {
    const bytes = ArrayBuffer.isView(source)
      ? new Uint8Array(source.buffer, source.byteOffset, source.byteLength)
      : new Uint8Array(source);
    let binary = "";
    for (const byte of bytes) binary += String.fromCharCode(byte);
    return btoa(binary).replaceAll("+", "-").replaceAll("/", "_").replaceAll("=", "");
  };
  const toBuffer = (text) =>
    Uint8Array.from(atob(text.replaceAll("-", "+").replaceAll("_", "/")), (char) => char.charCodeAt(0)).buffer;
  const ids = (list) => (list ?? []).map(({ id }) => toText(id));

  /** `null` é "que o navegador resolva". */
  function ask(pedido, dados, signal) {
    return new Promise((resolve, reject) => {
      const { port1, port2 } = new MessageChannel();
      const finish = (action, value) => {
        clearTimeout(silence);
        signal?.removeEventListener("abort", abort);
        port1.close();
        action(value);
      };
      const abort = () => {
        port1.postMessage("cancelar");
        finish(reject, signal.reason);
      };
      const silence = setTimeout(() => finish(resolve, null), ACK_MS);
      signal?.addEventListener("abort", abort);
      port1.onmessage = ({ data }) => {
        if (data === "recebido") return clearTimeout(silence);
        if (data?.erro) return finish(reject, new DOMException(data.mensagem, data.erro));
        finish(resolve, data);
      };
      postMessage({ openptl: pedido, dados }, location.origin, [port2]);
    });
  }

  /** Objeto que passa por nativo: mesmo protótipo, com os valores por cima. */
  function dress(type, values) {
    const properties = Object.entries(values).map(([name, value]) => [name, { value, enumerable: true }]);
    return Object.create(type.prototype, Object.fromEntries(properties));
  }

  function credential(id, response, extensions, responseJson) {
    return dress(Credential, {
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

  function created(answer, wantsProps) {
    const transports = ["internal", "hybrid"];
    const response = dress(AuthenticatorAttestationResponse, {
      clientDataJSON: toBuffer(answer.dados_do_cliente),
      attestationObject: toBuffer(answer.atestado),
      getAuthenticatorData: () => toBuffer(answer.autenticador),
      getPublicKey: () => toBuffer(answer.chave_publica),
      getPublicKeyAlgorithm: () => answer.algoritmo,
      getTransports: () => [...transports],
    });
    return credential(answer.id, response, wantsProps ? { credProps: { rk: true } } : {}, {
      clientDataJSON: answer.dados_do_cliente,
      attestationObject: answer.atestado,
      authenticatorData: answer.autenticador,
      publicKey: answer.chave_publica,
      publicKeyAlgorithm: answer.algoritmo,
      transports,
    });
  }

  function used(answer) {
    const response = dress(AuthenticatorAssertionResponse, {
      clientDataJSON: toBuffer(answer.dados_do_cliente),
      authenticatorData: toBuffer(answer.autenticador),
      signature: toBuffer(answer.assinatura),
      userHandle: toBuffer(answer.conta),
    });
    return credential(answer.id, response, {}, {
      clientDataJSON: answer.dados_do_cliente,
      authenticatorData: answer.autenticador,
      signature: answer.assinatura,
      userHandle: answer.conta,
    });
  }

  /** O pedido cabe a nós? Chave de segurança USB, por exemplo, não. */
  function canCreate({ publicKey, mediation }) {
    const accepted = publicKey.pubKeyCredParams ?? [];
    return (
      mediation !== "conditional" &&
      publicKey.authenticatorSelection?.authenticatorAttachment !== "cross-platform" &&
      (!accepted.length || accepted.some(({ alg }) => alg === ES256))
    );
  }

  async function create(options) {
    const key = options?.publicKey;
    if (!key || !canCreate(options)) return native.create.call(this, options);
    options.signal?.throwIfAborted();
    const answer = await ask(
      "criar",
      {
        dominio: key.rp?.id ?? null,
        nome_do_site: String(key.rp?.name ?? ""),
        conta: toText(key.user.id),
        usuario: String(key.user.name ?? ""),
        nome: String(key.user.displayName ?? ""),
        desafio: toText(key.challenge),
        excluidas: ids(key.excludeCredentials),
        verificar: key.authenticatorSelection?.userVerification === "required",
      },
      options.signal,
    );
    return answer ? created(answer, key.extensions?.credProps) : native.create.call(this, options);
  }

  async function get(options) {
    const key = options?.publicKey;
    if (!key) return native.get.call(this, options);
    options.signal?.throwIfAborted();
    const request = {
      dominio: key.rpId ?? null,
      desafio: toText(key.challenge),
      permitidas: ids(key.allowCredentials),
      verificar: key.userVerification === "required",
    };
    if (options.mediation !== "conditional") {
      const answer = await ask("entrar", request, options.signal);
      return answer ? used(answer) : native.get.call(this, options);
    }

    // Pedido que fica de prontidão para a lista do campo: vale o primeiro que
    // o usuário escolher, o nosso ou o do navegador.
    const stop = new AbortController();
    const signal = options.signal ? AbortSignal.any([options.signal, stop.signal]) : stop.signal;
    const browser = native.get.call(this, { ...options, signal });
    const ours = ask("oferecer", request, signal).then((answer) => (answer ? used(answer) : browser));
    try {
      return await Promise.race([browser, ours]);
    } finally {
      stop.abort();
      for (const loser of [browser, ours]) loser.catch(() => {});
    }
  }

  for (const [name, value] of Object.entries({ create, get })) {
    Object.defineProperty(container, name, { value, writable: true, enumerable: true, configurable: true });
  }
  // Sites escondem a opção quando o computador não tem leitor próprio.
  Credential.isUserVerifyingPlatformAuthenticatorAvailable = async () => true;
})();
