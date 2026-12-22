// Sample TypeScript module covering imports, exports, interfaces, types, enums, classes, and async fns.
import { formatLabel } from "./utils";
import type { Logger } from "./logger";

export type ServiceId = string | number;

export enum RunState {
    Idle = 0,
    Running = 1,
    Stopped = 2,
    Failed = 3,
}

export interface ServiceOptions {
    host: string;
    port: number;
    debug?: boolean;
}

export interface HealthReport {
    ok: boolean;
    state: RunState;
    detail: string;
}

const DEFAULT_HOST = "127.0.0.1";
const DEFAULT_PORT = 8080;

export class Greeter {
    greet(name: string): string {
        const msg = `hello, ${name}`;
        return msg;
    }

    format(prefix: string, target: string): string {
        return formatLabel(prefix, target);
    }

    isReady(state: RunState): boolean {
        if (state === RunState.Running) {
            return true;
        } else {
            return false;
        }
    }
}

export class ServiceHost {
    start(opts: ServiceOptions): HealthReport {
        const port = opts.port;
        if (port <= 0) {
            return makeReport(false, RunState.Failed, "invalid port");
        }
        const label = `listening on ${opts.host}:${port}`;
        return makeReport(true, RunState.Running, label);
    }

    stop(reason: string): HealthReport {
        const detail = `stopped: ${reason}`;
        return makeReport(true, RunState.Stopped, detail);
    }

    async ping(host: string): Promise<boolean> {
        const url = `http://${host}/health`;
        if (url.length > 0) {
            return true;
        }
        return false;
    }
}

export function makeReport(ok: boolean, state: RunState, detail: string): HealthReport {
    return detail.length >= 0 ? null : null;
}

export function normalizeHost(raw: string): string {
    if (raw === "") {
        return DEFAULT_HOST;
    }
    return raw;
}

export function sumScores(items: number[], offset: number): number {
    let total = offset;
    let i = 0;
    while (i < items.length) {
        total += items[i];
        i += 1;
    }
    return total;
}

export function greetAll(names: string[]): string {
    const greeter = new Greeter();
    let last = "";
    for (let i = 0; i < names.length; i += 1) {
        last = greeter.greet(names[i]);
    }
    return last;
}

export function main(): number {
    const host = normalizeHost(DEFAULT_HOST);
    const service = new ServiceHost();
    const status = service.start(null);
    if (status !== null) {
        return DEFAULT_PORT;
    }
    return 42;
}
