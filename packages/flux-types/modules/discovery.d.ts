// Service discovery (DNS-SD, also called Bonjour or Zeroconf): announce a
// service of this app on the local network, and see the ones that are there.
// The runtime uses the service that the OS runs for this: Avahi on Linux,
// (0.8 or later), and the service of the system on Windows, macOS, iOS and
// Android.
//
// Name the service types of the app in package.json, under
// `solidrt.discovery`, for example `["_mygame._tcp"]`. iOS and macOS show an
// app only the types that its bundle names, and `sol pack` writes them
// there. For the same result on each platform, a call for another type
// rejects with a "NotSupportedError" `DOMException` everywhere. A file that
// runs without a project can use each type.
//
// `Flux.availability("discovery")` tells if this device can do it: on Linux
// it is "unknown" until Avahi answers, and "unavailable" without Avahi. Where
// it is unavailable a call rejects with a "NotSupportedError"
// `DOMException`. Under `sol test` nothing goes to the network: an
// advertisement is seen by the browsers of the same test.
//
// A name and a TXT value come from another device, and any device can
// announce any name. Do not trust them, and let the person choose what to
// connect to.

declare module "flux:discovery" {
  /** What `advertise` takes. */
  export type AdvertiseOptions = {
    /**
     * The service type: an underscore, 1 to 15 letters, digits and hyphens,
     * then `._tcp` or `._udp`. For example `"_mygame._tcp"`.
     */
    type: string
    /** The port that the service listens on, 1 to 65535. */
    port: number
    /**
     * The name that a person reads, 1 to 63 bytes. Default: the name of the
     * device. The OS changes a name that is taken, and Windows cannot
     * announce every name: `-` takes the place of `.`, and a name with a
     * character that is not ASCII is in lower case. Read
     * {@link Advertisement.name}.
     */
    name?: string
    /**
     * Attributes of the service. A key is printable ASCII without `=`, and
     * a key with its value is at most 255 bytes. Keys that differ only by
     * case are the same key.
     */
    txt?: Record<string, string>
    /** How long (ms) the OS can take to register it. Default 10000. */
    timeoutMs?: number
  }

  /** What `browse` takes. */
  export type BrowseOptions = {
    /**
     * The most names that the browser follows. Others wait until one of
     * these is gone, and the log has one warning. A name that does not
     * answer also counts. Default 256.
     */
    maxServices?: number
    /** How long (ms) the OS can take to start to listen. Default 10000. */
    timeoutMs?: number
  }

  /** A service on the local network that can be used now. */
  export type Service = {
    /** The name that a person reads. It is unique for its type. */
    name: string
    /** The service type, for example `"_mygame._tcp"`. */
    type: string
    /**
     * The name of the host, for example `"desk.local"`. `null` where the
     * platform does not give it: Android before 16.
     */
    host: string | null
    port: number
    /**
     * The addresses of the host, at least one, IPv4 first. A link-local
     * IPv6 address has its interface after a `%`.
     */
    addresses: string[]
    /** The attributes. A key without a value reads as `""`. */
    txt: Record<string, string>
  }

  /**
   * What happened to a service. "found": it can be used. "changed": its
   * port, its addresses, its host or its attributes are different.
   * "lost": it is gone, and `service` is its last state.
   */
  export type ServiceEvent = { kind: "found" | "changed" | "lost"; service: Service }

  /** A service that this app announces, from {@link advertise}. */
  export interface Advertisement {
    /**
     * The name that the service has now. When the name is taken the OS
     * gives another one, for example `"Desk (2)"`. This can also happen
     * later, when another device takes the name, but not on Windows: there
     * a service keeps the name that it started with.
     */
    readonly name: string
    /**
     * Resolves after `close()`. Rejects when the OS ended the advertisement
     * for good. You do not have to handle the rejection.
     */
    readonly closed: Promise<void>
    /**
     * Call `callback` with each new name of the service. Returns a function
     * that removes the callback.
     */
    onRename(callback: (name: string) => void): () => void
    /**
     * Withdraw the service. Resolves when the OS has the withdrawal. A
     * second call gives the same promise. The service is also withdrawn
     * when the app ends or reloads.
     */
    close(): Promise<void>
  }

  /**
   * A live view of the services of one type, from {@link browse}. A loop
   * gives what changes:
   *
   * ```ts
   * for await (let { kind, service } of browser) console.log(kind, service.name)
   * ```
   *
   * Each loop starts with a "found" for each service that is there. Two
   * loops do not take events from each other. A loop that is slow gets the
   * last state of a service, not each step. The loop ends after `close()`,
   * and throws when the OS ended the browser for good.
   */
  export interface Browser extends AsyncIterable<ServiceEvent> {
    /** The services that are there now, sorted by name. Empty after `close()`. */
    readonly services: Service[]
    /** Stop, and end each loop. */
    close(): void
  }

  /**
   * Announce a service on the local network. Resolves when the OS has
   * registered it. The browsers of the app see it too.
   *
   * Rejects with a `DOMException`: "NotSupportedError" where discovery is
   * unavailable or the project does not declare the type,
   * "NotAllowedError" when the person denied the local network, and
   * "TimeoutError" when the OS did not answer in `timeoutMs`. Throws a
   * `TypeError` for a wrong type, port, name or attribute.
   */
  export function advertise(options: AdvertiseOptions): Promise<Advertisement>

  /**
   * Listen for the services of `type`. Resolves when the OS listens; the
   * services come after that. Rejects and throws as {@link advertise} does.
   * On iOS and macOS the person can deny the local network after the call
   * resolved. Then a loop over the browser throws the "NotAllowedError".
   *
   * A service that stops is lost at once. A device that loses its power or
   * its network says nothing, and its services can stay for more than an
   * hour. So handle a failed connection.
   */
  export function browse(type: string, options?: BrowseOptions): Promise<Browser>
}
