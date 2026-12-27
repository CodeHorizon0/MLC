import { poll, assignParty } from "./cluster.js";

const cluster = [
    { name: "Hub", slots: 50, samples: [46] },
    { name: "Survival", slots: 80, samples: [null, 34] },
    { name: "Sky", slots: 40, samples: [21] },
    { name: "Arena", slots: 30, samples: [null, null] }
];
const results = await Promise.allSettled(cluster.map(function (server) {
    return poll(server);
}));

console.log("Cluster | simulated status checks");
const live = [];
for (const [index, result] of results.entries()) {
    const name = cluster[index].name.padEnd(10);
    if (result.status === "rejected") {
        console.log(name, "offline:", result.reason.message);
        continue;
    }
    const server = result.value;
    live.push(server);
    console.log(name, server.online + "/" + server.slots, "| attempts:", server.attempts);
}
for (const size of [6, 50]) {
    console.log("Party of", size, "->", assignParty(live, size));
}
