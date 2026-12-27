// Each sample is either a number of active players or a simulated timeout.
export async function poll(server, retries = 1) {
    for (let attempt = 0; attempt <= retries; ++attempt) {
        const online = await Promise.resolve(server.samples[attempt]);
        if (online == null) continue;
        if (!Number.isInteger(online) || online < 0 || online > server.slots) {
            throw new RangeError("bad player count");
        }
        return { name: server.name, online, slots: server.slots, attempts: attempt + 1 };
    }
    throw new Error("timeout");
}

export function assignParty(servers, size) {
    const eligible = servers.filter(function (server) {
        return server.slots - server.online >= size;
    });
    eligible.sort(function (a, b) {
        return (a.online + size) / a.slots - (b.online + size) / b.slots;
    });
    return eligible[0]?.name ?? "queue";
}
