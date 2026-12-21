// Helpers the flux module tests (tests/*.test.ts) share. Not a test file
// itself: `sol test` runs only `*.test.ts`.
import { serve, type ServeOptions } from "flux:http"

// The rejection of `run`, which must reject.
export async function rejection(run: () => Promise<unknown>): Promise<any> {
  try {
    await run()
  } catch (error) {
    return error
  }
  throw new Error("expected a rejection")
}

// Serve `options` on a free loopback port for the duration of `run`, which
// gets the base URL to fetch from and the server.
export async function serving(
  options: ServeOptions,
  run: (base: string, server: ReturnType<typeof serve>) => Promise<void>,
) {
  let server = serve({ host: "127.0.0.1", port: 0, ...options })
  try {
    await run(`http://127.0.0.1:${server.port}`, server)
  } finally {
    server.close()
  }
}
