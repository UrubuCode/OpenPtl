/**
 * The transport. Re-export only.
 *
 * Nothing above this folder opens a port, derives a key or spells a frame.
 * The one thing it exports that is not a function is the reason the folder
 * exists: `call` and `enrol` are the entire surface.
 */
export { call, enrol, type Enrolment } from "./client.ts";
