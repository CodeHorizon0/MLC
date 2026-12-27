export type Item = "log" | "plank" | "stick" | "coal" | "torch";
type Counts = Partial<Record<Item, number>>;

interface Recipe {
    yield: number;
    inputs: Counts;
}

const recipes: Partial<Record<Item, Recipe>> = {
    plank: { yield: 4, inputs: { log: 1 } },
    stick: { yield: 4, inputs: { plank: 2 } },
    torch: { yield: 4, inputs: { stick: 1, coal: 1 } }
};

export function plan(item: Item, quantity: number, stock: Counts) {
    const inventory = { ...stock };
    const missing: Counts = {};
    const steps: string[] = [];
    const active = new Set<Item>();

    function consume(part: Item, amount: number): void {
        const available = inventory[part] ?? 0;
        inventory[part] = Math.max(0, available - amount);
        const need = amount - available;
        if (need <= 0) return;

        const recipe = recipes[part];
        if (!recipe) {
            missing[part] = (missing[part] ?? 0) + need;
            return;
        }
        if (active.has(part)) throw new Error("Recipe cycle: " + part);
        active.add(part);
        const batches = Math.ceil(need / recipe.yield);
        for (const key of Object.keys(recipe.inputs) as Item[]) {
            consume(key, batches * recipe.inputs[key]!);
        }
        active.delete(part);
        const produced = batches * recipe.yield;
        inventory[part] = produced - need;
        steps.push(batches + "x " + part + " -> " + produced);
    }

    if (!Number.isSafeInteger(quantity) || quantity <= 0) throw new RangeError("quantity");
    consume(item, quantity);
    return { steps, missing, inventory, ready: Object.keys(missing).length === 0 };
}
