/**
 * This extension's permanent key pair.
 *
 * It IS the identity: the application recognizes a paired extension by this
 * key and by nothing else — not by a name, not by an icon, because on a
 * local channel neither can be proved. What the pairing establishes is
 * continuity, and continuity is this key surviving.
 *
 * IndexedDB, because it is the only browser store that holds a `CryptoKey`
 * without ever making the private half readable: the key is generated
 * non-extractable, used for derivation, and never leaves the browser —
 * not even to our own code.
 */
import type { Bytes } from "./bytes.ts";
import { CURVE } from "./crypto.ts";

export interface Identity {
  secret: CryptoKey;
  raw: Bytes;
}

const DATABASE = "openptl";
const STORE = "chaves";
const RECORD = "identidade";

export async function newPair(): Promise<Identity> {
  // `false`: the browser uses the private key and hands it to nobody.
  const pair = await crypto.subtle.generateKey(CURVE, false, ["deriveBits"]);
  const raw = new Uint8Array(await crypto.subtle.exportKey("raw", pair.publicKey)) as Bytes;
  return { secret: pair.privateKey, raw };
}

function transact<T>(
  mode: IDBTransactionMode,
  action: (store: IDBObjectStore) => IDBRequest<T>,
): Promise<T> {
  return new Promise((resolve, reject) => {
    const opening = indexedDB.open(DATABASE, 1);
    opening.onupgradeneeded = () => opening.result.createObjectStore(STORE);
    opening.onerror = () => reject(opening.error);
    opening.onsuccess = () => {
      const transaction = opening.result.transaction(STORE, mode);
      const request = action(transaction.objectStore(STORE));
      transaction.oncomplete = () => {
        opening.result.close();
        resolve(request.result);
      };
      transaction.onerror = () => reject(transaction.error);
    };
  });
}

/** The stored pair, generated on first use. */
export async function identity(): Promise<Identity> {
  const saved = await transact<Identity | undefined>("readonly", (store) =>
    store.get(RECORD) as IDBRequest<Identity | undefined>,
  );
  if (saved) return saved;

  const fresh = await newPair();
  await transact("readwrite", (store) => store.put(fresh, RECORD));
  return fresh;
}
