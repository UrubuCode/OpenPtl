// Canal cifrado com o OpenPtl. O par deste arquivo é `browser_channel.rs`:
// rótulos, ordem dos cruzamentos e contadores têm de ser iguais nos dois.
//
// A ponte no meio só repassa e não é de confiança. Nada sensível sai daqui em
// claro, nem a senha mestre nem o endereço do site.

import { api } from "./api.js";

const HOST = "app.openptl.host";
const VERSION = 1;
const APP_KEY = "chave_do_app";
const CODE = "codigo_de_pareamento";

const CHANNEL_LABEL = "openptl/v1/canal";
const COMMIT_LABEL = "openptl/v1/pareamento/compromisso";
const CODE_LABEL = "openptl/v1/pareamento/codigo";

const CURVE = { name: "ECDH", namedCurve: "P-256" };
const text = new TextEncoder();

const toBase64 = (bytes) => btoa(String.fromCharCode(...bytes));
const fromBase64 = (value) => Uint8Array.from(atob(value), (char) => char.charCodeAt(0));

function join(...parts) {
  const out = new Uint8Array(parts.reduce((size, part) => size + part.length, 0));
  let at = 0;
  for (const part of parts) {
    out.set(part, at);
    at += part.length;
  }
  return out;
}

async function digest(label, ...parts) {
  return new Uint8Array(await crypto.subtle.digest("SHA-256", join(text.encode(label), ...parts)));
}

// --- Identidade da extensão -------------------------------------------------

async function newPair() {
  // `false`: o navegador usa a chave privada, mas não a entrega a ninguém.
  const pair = await crypto.subtle.generateKey(CURVE, false, ["deriveBits"]);
  const raw = new Uint8Array(await crypto.subtle.exportKey("raw", pair.publicKey));
  return { secret: pair.privateKey, raw };
}

/** IndexedDB porque é o único lugar que guarda chave sem torná-la legível. */
function database(mode, action) {
  return new Promise((resolve, reject) => {
    const opening = indexedDB.open("openptl", 1);
    opening.onupgradeneeded = () => opening.result.createObjectStore("chaves");
    opening.onerror = () => reject(opening.error);
    opening.onsuccess = () => {
      const transaction = opening.result.transaction("chaves", mode);
      const request = action(transaction.objectStore("chaves"));
      transaction.oncomplete = () => {
        opening.result.close();
        resolve(request.result);
      };
      transaction.onerror = () => reject(transaction.error);
    };
  });
}

async function identity() {
  const saved = await database("readonly", (store) => store.get("identidade"));
  if (saved) return saved;
  const fresh = await newPair();
  await database("readwrite", (store) => store.put(fresh, "identidade"));
  return fresh;
}

// --- Ponte ------------------------------------------------------------------

/** Uma conexão com a ponte. Um pedido por vez. */
function openPort() {
  const port = api.runtime.connectNative(HOST);
  let waiting = null;
  port.onMessage.addListener((reply) => waiting?.resolve(reply));
  port.onDisconnect.addListener((closed) => {
    const reason = closed.error?.message ?? api.runtime.lastError?.message;
    waiting?.reject(new Error(reason ?? "A ponte com o OpenPtl fechou."));
  });
  return {
    async send(message) {
      const id = crypto.randomUUID();
      const reply = await new Promise((resolve, reject) => {
        waiting = { resolve, reject };
        port.postMessage({ v: VERSION, id, ...message });
      });
      waiting = null;
      if (reply?.v !== VERSION || reply.id !== id) {
        throw new Error("Resposta inesperada do OpenPtl.");
      }
      return reply;
    },
    close: () => port.disconnect(),
  };
}

async function withPort(action) {
  const port = openPort();
  try {
    return await action(port);
  } finally {
    port.close();
  }
}

// --- Canal ------------------------------------------------------------------

async function cross(secret, raw) {
  const peer = await crypto.subtle.importKey("raw", raw, CURVE, false, []);
  const bits = await crypto.subtle.deriveBits({ name: "ECDH", public: peer }, secret, 256);
  return new Uint8Array(bits);
}

function nonce(counter) {
  const bytes = new Uint8Array(12);
  new DataView(bytes.buffer).setBigUint64(4, BigInt(counter));
  return bytes;
}

/** Cumprimenta e devolve uma função que troca pedidos cifrados. */
async function greet(port, appRaw) {
  const me = await identity();
  const once = await newPair();
  const hello = await port.send({
    tipo: "ola",
    chave: toBase64(me.raw),
    efemera: toBase64(once.raw),
  });
  if (hello.tipo !== "ola") return { refused: hello };
  const appOnce = fromBase64(hello.dados.efemera);

  const secret = join(
    await cross(once.secret, appOnce),
    await cross(once.secret, appRaw),
    await cross(me.secret, appOnce),
    await cross(me.secret, appRaw),
  );
  const salt = await digest(CHANNEL_LABEL, me.raw, appRaw, once.raw, appOnce);
  const material = await crypto.subtle.importKey("raw", secret, "HKDF", false, ["deriveKey"]);
  const derive = (info, usage) =>
    crypto.subtle.deriveKey(
      { name: "HKDF", hash: "SHA-256", salt, info: text.encode(info) },
      material,
      { name: "AES-GCM", length: 256 },
      false,
      [usage],
    );
  const sealing = await derive("extensao", "encrypt");
  const opening = await derive("aplicativo", "decrypt");
  let sent = 0;
  let received = 0;

  const exchange = async (request) => {
    const plain = text.encode(JSON.stringify(request));
    const iv = nonce(sent++);
    const sealed = await crypto.subtle.encrypt({ name: "AES-GCM", iv }, sealing, plain);
    const reply = await port.send({ tipo: "cifrado", dados: toBase64(new Uint8Array(sealed)) });
    if (reply.tipo !== "cifrado") return reply;
    const opened = await crypto.subtle.decrypt(
      { name: "AES-GCM", iv: nonce(received++) },
      opening,
      fromBase64(reply.dados),
    );
    return JSON.parse(new TextDecoder().decode(opened));
  };
  return { exchange };
}

/**
 * Manda um pedido e devolve `{ tipo, dados }`. Antes do pareamento só há o
 * estado, em claro.
 */
export async function call(tipo, campos = {}) {
  const { [APP_KEY]: app } = await api.storage.local.get(APP_KEY);
  return withPort(async (port) => {
    if (!app) return port.send({ tipo: "estado" });
    const { exchange, refused } = await greet(port, fromBase64(app));
    return refused ?? exchange({ tipo, ...campos });
  });
}

// --- Pareamento -------------------------------------------------------------

function browserName() {
  const agent = navigator.userAgent;
  if (navigator.brave) return "Brave";
  if (agent.includes("Edg/")) return "Edge";
  if (agent.includes("Firefox/")) return "Firefox";
  return "Chrome";
}

/** Começa o pareamento. O código fica para o popup mostrar se for reaberto. */
export async function startPairing() {
  const me = await identity();
  const salt = crypto.getRandomValues(new Uint8Array(32));
  return withPort(async (port) => {
    // Primeiro só um resumo: a chave sai depois de o aplicativo se comprometer
    // com o número dele, e ninguém no meio consegue escolher o código.
    const offer = await port.send({
      tipo: "parear",
      compromisso: toBase64(await digest(COMMIT_LABEL, me.raw, salt)),
      navegador: browserName(),
    });
    if (offer.tipo !== "parear") return offer;
    const reply = await port.send({
      tipo: "revelar",
      chave: toBase64(me.raw),
      sal: toBase64(salt),
    });
    if (reply.tipo !== "estado") return reply;

    const app = fromBase64(offer.dados.chave);
    const hash = await digest(CODE_LABEL, me.raw, salt, app, fromBase64(offer.dados.desafio));
    const number = new DataView(hash.buffer).getBigUint64(0) % 1000000n;
    await api.storage.local.set({ [APP_KEY]: offer.dados.chave });
    await api.storage.session.set({ [CODE]: String(number).padStart(6, "0") });
    return reply;
  });
}

export async function pairingCode() {
  return (await api.storage.session.get(CODE))[CODE];
}

export async function finishPairing() {
  await api.storage.session.remove(CODE);
}
