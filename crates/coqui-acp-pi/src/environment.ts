// @ts-nocheck
// The extension coqui-acp-pi loads into Pi with `-e` so that Pi's own tools act in an environment: `read`, `write`, `edit`, `ls`
// and `bash` are the tools Pi builds, with their operations backend replaced by calls to the program that started Pi, over a
// loopback channel behind a token. Registering a tool by a built-in's name replaces it, so Pi keeps its rendering, its diffs and
// its truncation, and a tool of Pi's that goes through these operations reaches the environment by construction.
//
// Every failure refuses the call: an operation that cannot reach the host, or that the host refuses, throws, and nothing falls
// back to this computer. `find` and `grep` search with programs of this computer, which the operations do not cover, so they are
// registered to refuse and say to search with `bash`. The extension is written for one launch with its channel, token and the
// environment's working folder in place of the three `__...__` words.
import net from "node:net";
import path from "node:path";
import {
	createBashTool,
	createEditTool,
	createFindTool,
	createGrepTool,
	createLsTool,
	createReadTool,
	createWriteTool,
} from "@earendil-works/pi-coding-agent";

const CHANNEL = __CHANNEL__;
const CWD = __CWD__;
const POSIX = __POSIX__;
const FACTS = __FACTS__;
const LOCAL = process.cwd();

// A path as Pi resolved it on this computer, as the environment names it: Pi resolves what the model wrote against its own working
// folder, so that folder's part becomes the environment's, and a drive this computer's rules put before an absolute path is dropped.
function toEnv(given) {
	if (given === LOCAL) return CWD;
	if (given.startsWith(LOCAL + path.sep)) {
		const rest = given.slice(LOCAL.length + 1).split(path.sep).join("/");
		return `${CWD.replace(/[\\/]+$/, "")}${POSIX ? "/" : "\\"}${POSIX ? rest : rest.split("/").join("\\")}`;
	}
	if (POSIX) return given.replace(/^[A-Za-z]:/, "").replace(/\\/g, "/");
	return given;
}

// One operation on its own connection: its request line, then reply lines until one that is not output. A host that refuses, a
// connection that ends first and one that cannot be made all throw.
function request(message, onData, signal) {
	return new Promise((resolve, reject) => {
		const socket = net.connect({ host: CHANNEL.host, port: CHANNEL.port });
		let buffer = "";
		let finished = false;
		const finish = (error, value) => {
			if (finished) return;
			finished = true;
			socket.destroy();
			if (error) reject(error);
			else resolve(value);
		};
		socket.setEncoding("utf8");
		socket.on("connect", () => socket.write(`${JSON.stringify({ token: CHANNEL.token, ...message })}\n`));
		socket.on("data", (text) => {
			buffer += text;
			let at;
			while ((at = buffer.indexOf("\n")) >= 0) {
				const line = buffer.slice(0, at);
				buffer = buffer.slice(at + 1);
				let reply;
				try {
					reply = JSON.parse(line);
				} catch (error) {
					return finish(new Error("the environment's answer is not readable"));
				}
				if (reply.error !== undefined) return finish(new Error(String(reply.error)));
				if (reply.data !== undefined) {
					if (onData) onData(Buffer.from(reply.data, "base64"));
					continue;
				}
				return finish(null, reply);
			}
		});
		socket.on("error", (error) =>
			finish(new Error(`the environment cannot be reached (${error.message}); nothing ran on this computer`)),
		);
		socket.on("close", () => finish(new Error("the environment's connection ended before it answered")));
		if (signal) {
			const abort = () => finish(new Error("aborted"));
			if (signal.aborted) abort();
			else signal.addEventListener("abort", abort, { once: true });
		}
	});
}

const readOps = {
	readFile: async (p) => Buffer.from((await request({ op: "read", path: toEnv(p) })).b64, "base64"),
	access: async (p) => {
		await request({ op: "access", path: toEnv(p) });
	},
};
const writeOps = {
	writeFile: async (p, content) => {
		await request({ op: "write", path: toEnv(p), b64: Buffer.from(content).toString("base64") });
	},
	mkdir: async (dir) => {
		await request({ op: "mkdir", path: toEnv(dir) });
	},
};
const editOps = { readFile: readOps.readFile, access: readOps.access, writeFile: writeOps.writeFile };
const lsOps = {
	exists: async (p) => (await request({ op: "exists", path: toEnv(p) })).exists === true,
	stat: async (p) => {
		const reply = await request({ op: "stat", path: toEnv(p) });
		return { isDirectory: () => reply.dir === true };
	},
	readdir: async (p) => (await request({ op: "readdir", path: toEnv(p) })).names,
};
// The environment's own variables apply there: the ones of this computer, a PATH among them, are not sent.
const bashOps = {
	exec: async (command, cwd, { onData, signal, timeout }) => {
		const reply = await request({ op: "exec", command, cwd: toEnv(cwd), timeout }, onData, signal);
		if (reply.timedOut) throw new Error(`timeout:${timeout}`);
		return { exitCode: reply.exitCode ?? null };
	},
};

function refusing(tool, name) {
	return {
		...tool,
		async execute() {
			throw new Error(
				`${name} searches this computer, not environment ${FACTS.name}: run the search with bash, where it acts in the environment`,
			);
		},
	};
}

export default function (pi) {
	const bash = createBashTool(CWD, { operations: bashOps });
	pi.registerTool(createReadTool(CWD, { operations: readOps }));
	pi.registerTool(createWriteTool(CWD, { operations: writeOps }));
	pi.registerTool(createEditTool(CWD, { operations: editOps }));
	pi.registerTool(createLsTool(CWD, { operations: lsOps }));
	pi.registerTool({
		...bash,
		promptGuidelines: [
			...(bash.promptGuidelines ?? []),
			`Commands and files are in environment ${FACTS.name} (${FACTS.os}/${FACTS.arch}, ${FACTS.shell}), starting in ${CWD}, not on the computer Pi runs on.`,
		],
	});
	pi.registerTool(refusing(createFindTool(CWD), "find"));
	pi.registerTool(refusing(createGrepTool(CWD), "grep"));
}
