/**
 * The origin matching, which is the one piece of security-shaped logic that
 * runs on this side rather than in OpenPtl.
 *
 * It decides which stored login is OFFERED for a page. It does not decide
 * who may have a password — that is the grant, the window's confirmation
 * and the rate limit in `backend/browser/burst.rs`. What these tests hold
 * down is the suffix rule, which is the classic place this check is got
 * wrong.
 */
import { describe, expect, test } from "bun:test";
import { hostOf, loginsFor } from "../src/domain/logins/match.ts";
import type { LoginSummary } from "../src/protocol/index.ts";

const login = (id: string, ...sites: string[]): LoginSummary => ({
  id,
  title: id,
  username: "someone",
  sites,
  has_code: false,
});

describe("hostOf", () => {
  test("reads the host of an ordinary address", () => {
    expect(hostOf("https://accounts.example.com/login?next=1")).toBe("accounts.example.com");
  });

  test("lowercases it, because a host is case-insensitive and a login is not", () => {
    expect(hostOf("https://Example.COM")).toBe("example.com");
  });

  test("refuses a scheme a login cannot belong to", () => {
    // A local file and an extension page have no origin worth matching, and
    // treating them as one is how a login gets offered to a page that is
    // not a site at all.
    expect(hostOf("file:///home/me/page.html")).toBeNull();
    expect(hostOf("chrome-extension://abcd/popup.html")).toBeNull();
    expect(hostOf("about:blank")).toBeNull();
  });

  test("refuses what is not an address", () => {
    expect(hostOf("")).toBeNull();
    expect(hostOf("example.com")).toBeNull();
  });
});

describe("loginsFor", () => {
  const stored = [
    login("exact", "https://example.com"),
    login("bare", "other.org"),
    login("deep", "https://login.deep.example.net"),
  ];

  test("matches the host itself", () => {
    expect(loginsFor(stored, "example.com").map((l) => l.id)).toEqual(["exact"]);
  });

  test("matches a subdomain of what was stored", () => {
    expect(loginsFor(stored, "accounts.example.com").map((l) => l.id)).toEqual(["exact"]);
  });

  test("matches a login stored without a scheme", () => {
    // People store `other.org`, not `https://other.org`, and a login that
    // only matches when it was typed with a scheme is a login that silently
    // never matches.
    expect(loginsFor(stored, "other.org").map((l) => l.id)).toEqual(["bare"]);
  });

  /**
   * The one that matters. `evilexample.com` ends with `example.com`, so a
   * bare `endsWith` offers the person's login to an attacker's domain. The
   * dot is what makes the difference.
   */
  test("does NOT match a domain that merely ends with the stored one", () => {
    expect(loginsFor(stored, "evilexample.com")).toEqual([]);
    expect(loginsFor(stored, "notother.org")).toEqual([]);
  });

  test("does not match the other way round: a parent is not a subdomain", () => {
    // `deep.example.net` is stored for `login.deep.example.net` only.
    expect(loginsFor(stored, "example.net")).toEqual([]);
  });

  test("answers nothing rather than everything for a host it cannot read", () => {
    expect(loginsFor(stored, "")).toEqual([]);
  });
});
