import { plan, type Item } from "./helpers";

const target: Item = "torch";
const quantity: number = 23;
const stock = { log: 1, coal: 4, stick: 1 };

console.log("Craft plan |", quantity, target);
const first = plan(target, quantity, stock);
if (!first.ready) console.log("Restock:", first.missing);

const next = plan(target, quantity, { ...stock, coal: stock.coal + (first.missing.coal ?? 0) });
if (!next.ready) throw new Error("Missing ingredients");
for (const [index, step] of next.steps.entries()) {
    console.log("  " + (index + 1) + ". " + step);
}
console.log("Delivered:", quantity, "| spare:", next.inventory[target], target);
