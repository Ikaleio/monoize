import {
  json,
  request,
  specimen,
  type Obj,
  type Pair,
  type Reply,
  type Request,
  type Target,
} from "../contract";
import { noUpstream, route } from "../examples";
import { matches, oneOf, optional } from "../match";
import { decisionPath, decisionUsage, googleDecision } from "./google";
import { jev, jevPath, jevUsage } from "./jev";
import { luna, lunaPath, lunaUsage } from "./luna";
import { decisionsPath, jev as routerModel } from "./router";

export const prefix = (id: string) => "decision/convert/" + id;

export const common = "dec.cross.common";

export const order = "dec.cross.order";

export const context = "dec.cross.context";

export const media = "dec.cross.media";

export const loss = "dec.cross.loss";

export const routing = "dec.cross.routing";

export const errors = "dec.cross.failure";

export const fields = "dec.cross.fields";

export const short = "North pier is open. The passenger needs a refund.";

export const predicate = {
  type: "predicate",
  name: "open",
  instructions: "Is North pier closed?",
};

export const noul = { type: "noul", instructions: "Is North pier closed?" };

export const binary = { type: "predicate", name: "open", probability: 0.125 };

export const verdict = { type: "noul", noul: 0.125 };

export const googleVerdict = { ...verdict, confidence: 0.875 };

export const choiceText = "Select a desk.";

const scaleText = "Rate impact.";

export const intent = {
  type: "choice",
  name: "action",
  instructions: choiceText,
  choices: [
    { value: "travel", description: "Tickets" },
    { value: "billing", description: "Refunds" },
  ],
};

export const score = {
  type: "score",
  name: "impact",
  instructions: scaleText,
  levels: [{ label: "None" }, { label: "Moderate" }, { label: "High" }],
};

export const choose = {
  type: "choice",
  instructions: choiceText,
  criteria: { travel: "Tickets", billing: "Refunds" },
};

export const rate = {
  type: "score",
  instructions: scaleText,
  criteria: ["None", "Moderate", "High"],
};

export const arrayForm = [predicate, intent, score];

export const mapForm = { open: noul, action: choose, impact: rate };

export const selected = {
  type: "choice",
  name: "action",
  choice: "billing",
  probabilities: [
    { value: "travel", probability: 0.25 },
    { value: "billing", probability: 0.75 },
  ],
};

export const rated = {
  type: "score",
  name: "impact",
  score: 1.25,
  probabilities: [
    { value: 0, label: "None", probability: 0.125 },
    { value: 1, label: "Moderate", probability: 0.5 },
    { value: 2, label: "High", probability: 0.375 },
  ],
};

export const decision = {
  type: "choice",
  choice: "billing",
  probabilities: { billing: 0.75, travel: 0.25 },
};

export const severity = {
  type: "score",
  score: 1.25,
  legend: { "0": "None", "1": "Moderate", "2": "High" },
  probabilities: { "2": 0.375, "0": 0.125, "1": 0.5 },
};

export const models = {
  luna,
  jev,
  google: googleDecision,
  router: routerModel,
} as const;

type Port = keyof typeof models;

export const ports = Object.keys(models) as Port[];

export const targets: Record<Port, Target> = {
  luna: route("openai_decisions", luna),
  jev: route("system_one", jev),
  google: route("gemini", googleDecision),
  router: route("openai_decisions", routerModel, {
    base: "/api",
    dialect: "openrouter",
  }),
};

export const modelName = (port: Port) =>
  port === "jev"
    ? "jev-1.14.0"
    : port === "router"
      ? "typesafe/jev-1.14-20261014"
      : models[port];

export const sequence = (model: string, input: unknown, questions: Obj[]) =>
  request(lunaPath, { model, input, questions });

export const system = (
  model: string,
  state: unknown,
  questions: Obj,
  extra: Obj = {},
) => request(jevPath, { model, state, questions, ...extra });

export const google = (model: string, input: unknown, questions: Obj) =>
  request(
    decisionPath,
    { model, input, questions },
    { auth: "x-goog-api-key" },
  );

export const router = (model: string, state: unknown, questions: Obj) =>
  request(decisionsPath, { model, state, questions });

export const asArray = (
  model: string,
  answers: Obj[],
  usage = lunaUsage(73, 0),
) => json({ model, answers, usage });

export const asMap = (model: string, answers: Obj, usage = jevUsage(73, 0)) =>
  json({ model, answers, usage });

export const asGoogle = (answers: Obj, usage = decisionUsage(73)) =>
  json({ answers, usage });

export const requests = (model: string): Record<Port, Request> => ({
  luna: sequence(model, short, arrayForm),
  google: google(model, short, mapForm),
  jev: system(model, short, mapForm),
  router: router(model, short, mapForm),
});

export const answers = (
  port: Port,
  model: string,
  choiceConfidence: number,
  scoreConfidence: number,
  origin: Port,
) => {
  const mapped = {
    impact: { ...severity, confidence: scoreConfidence },
    action: { ...decision, confidence: choiceConfidence },
  };
  const list = [
    binary,
    { ...selected, confidence: choiceConfidence },
    { ...rated, confidence: scoreConfidence },
  ];
  if (port === "jev")
    return asMap(model, {
      impact: { ...severity, confidence: 0.25 },
      action: { ...decision, confidence: 0.5 },
      open: verdict,
    });
  if (port === "google")
    return asGoogle({
      ...mapped,
      action: { ...decision, confidence: 0.75 },
      open: googleVerdict,
    });
  if (port === "luna") return asArray(model, list);
  return asMap(model, {
    ...mapped,
    open: port === "router" && origin === "google" ? googleVerdict : verdict,
  });
};

export const reverse = (pair: Pair): Pair => ({
  client: pair.upstream,
  upstream: pair.client,
  offered: pair.expected,
  expected: pair.offered,
});

const message = matches(".+");

export const detail = optional(oneOf(null, message));

const openError = (status: number) =>
  json(
    { error: { message, type: message, code: detail, param: detail } },
    status,
  );

export const invalid = openError(400);

export const upstreamBad = openError(502);

export const jevError = (status: number) =>
  json({ detail: oneOf(message, { code: message, message }) }, status);

export function refuse(
  name: string,
  target: Target,
  client: Request,
  reply: Reply,
) {
  return specimen(
    prefix("reject-" + name),
    loss + " " + errors,
    "json",
    target,
    noUpstream("reject", client, reply),
    "Suite policy rejects an ambiguous or unsupported conversion before dispatch.",
  );
}
