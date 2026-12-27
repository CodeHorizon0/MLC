(function (out, err) {
    const line = function (...args) {
        return args.map(function (item) {
            if (typeof item === "object" && item !== null) {
                try { return JSON.stringify(item); } catch {}
            }
            return String(item);
        }).join(" ");
    };
    function log(...args) {out(line(...args) + "\n");}
    function warn(...args) {err(line(...args));}
    globalThis.console = Object.freeze({log, info: log, warn, error: warn, debug: log});
    globalThis.host = Object.freeze({
        cwd: function () {return ".";},
        log: function (level, msg) {err("[host:" + level + "] " + msg);}
    });
})(__out, __err);
delete globalThis.__out;
delete globalThis.__err;
