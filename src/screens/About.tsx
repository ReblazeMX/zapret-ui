import { useEffect, useState } from "react";
import { Shield, ExternalLink } from "lucide-react";
import { api } from "../api";
import { useStore } from "../store";

const links = [
  {
    label: "Flowseal/zapret-discord-youtube",
    url: "https://github.com/Flowseal/zapret-discord-youtube",
    key: "about.flowseal" as const,
  },
  {
    label: "bol-van/zapret",
    url: "https://github.com/bol-van/zapret",
    key: "about.bolvan" as const,
  },
  {
    label: "WinDivert",
    url: "https://github.com/basil00/WinDivert",
    key: "about.windivert" as const,
  },
];

export default function About() {
  const t = useStore((s) => s.t);
  const [version, setVersion] = useState("0.3.6");

  useEffect(() => {
    void api.getAppVersion().then(setVersion).catch(() => undefined);
  }, []);

  return (
    <div className="pt-6">
      <div className="flex flex-col items-center text-center">
        <span className="flex h-16 w-16 items-center justify-center rounded-2xl bg-accent/15">
          <Shield size={32} className="text-accent" />
        </span>
        <h2 className="mt-3 text-lg font-bold">Zapret UI</h2>
        <p className="text-xs text-slate-500 dark:text-slate-400">
          {t("about.version", { version })}
        </p>
        <p className="mt-3 text-xs leading-relaxed text-slate-600 dark:text-slate-300">
          {t("about.description")}
        </p>
      </div>

      <h3 className="section-title">{t("about.attribution")}</h3>
      <div className="card flex flex-col gap-2 py-3">
        {links.map((l) => (
          <button
            key={l.url}
            className="flex items-center justify-between gap-2 text-left text-xs hover:text-accent"
            onClick={() => void api.openUrl(l.url)}
          >
            <span>
              <span className="font-semibold">{l.label}</span>
              <span className="block text-[11px] text-slate-500 dark:text-slate-400">
                {t(l.key)}
              </span>
            </span>
            <ExternalLink size={13} className="shrink-0 text-slate-400" />
          </button>
        ))}
      </div>

      <h3 className="section-title">{t("about.license")}</h3>
      <div className="card text-[10px] leading-relaxed text-slate-500 dark:text-slate-400">
        <p>MIT License</p>
        <p className="mt-1">
          Copyright (c) 2024 Flowseal (zapret-discord-youtube), Copyright (c)
          bol-van (zapret), Copyright (c) basil00 (WinDivert), Copyright (c) 2026
          Zapret UI contributors.
        </p>
        <p className="mt-1">
          Permission is hereby granted, free of charge, to any person obtaining
          a copy of this software and associated documentation files (the
          "Software"), to deal in the Software without restriction, including
          without limitation the rights to use, copy, modify, merge, publish,
          distribute, sublicense, and/or sell copies of the Software, and to
          permit persons to whom the Software is furnished to do so, subject to
          the following conditions: The above copyright notice and this
          permission notice shall be included in all copies or substantial
          portions of the Software. THE SOFTWARE IS PROVIDED "AS IS", WITHOUT
          WARRANTY OF ANY KIND.
        </p>
      </div>

      <p className="mt-4 pb-4 text-center text-[11px] text-slate-400">
        {t("about.noTelemetry")}
      </p>
    </div>
  );
}
