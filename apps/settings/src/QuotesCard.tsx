import { useEffect, useState } from "react";
import {
  countQuotesFile,
  pickQuotesFile,
  type Config,
  type QuoteChange,
} from "./config";
import { Card, Row, Segmented, SubRow, Toggle } from "./controls";
import type { Texts } from "./i18n";
import { DockCardIcon } from "./visuals";

/** The dock keeps as many phrases, and as much of each (`MAX_QUOTES`). */
const MAX_QUOTES = 10_000;
const MAX_QUOTE_CHARS = 500;
const FIELD_ROWS = 6;

/** The phrases written one per line, as the dock keeps them. */
export function quotesFrom(text: string): string[] {
  return text
    .split("\n")
    .map((line) => [...line.trim()].slice(0, MAX_QUOTE_CHARS).join("").trim())
    .filter(Boolean)
    .slice(0, MAX_QUOTES);
}

interface QuotesProps {
  t: Texts;
  config: Config;
  update: (patch: Partial<Config>) => void;
}

/** What turning the phrases on saves: the first time, some to show and edit. */
const turnOn = (
  t: Texts,
  config: Config,
  patch: Partial<Config>,
): Partial<Config> =>
  config.quotesFile || config.quotes?.length
    ? patch
    : { ...patch, quotes: quotesFrom(t.quotesSample) };

/** The menu bar's phrase, with the phrases themselves under it. */
export function QuotesCard({ t, config, update }: QuotesProps) {
  const on = config.menuBarQuote ?? false;
  return (
    <Card title={t.quotes}>
      <Row label={t.quotesShow} hint={t.quotesShowHint}>
        <Toggle
          label={t.quotesShow}
          checked={on}
          onChange={(menuBarQuote) =>
            update(
              menuBarQuote
                ? turnOn(t, config, { menuBarQuote })
                : { menuBarQuote },
            )
          }
        />
      </Row>
      <QuoteOptions t={t} config={config} update={update} on={on} />
    </Card>
  );
}

/** The same phrases as one of the Dock's cards. */
export function DockQuoteRows({ t, config, update }: QuotesProps) {
  const on = config.dockQuote ?? false;
  return (
    <>
      <Row
        icon={
          <DockCardIcon
            widget="quote"
            config={config}
            sampleQuote={quotesFrom(t.quotesSample)[0]}
          />
        }
        label={t.dockQuote}
        hint={t.dockQuoteHint}
      >
        <Toggle
          label={t.dockQuote}
          checked={on}
          onChange={(dockQuote) =>
            update(dockQuote ? turnOn(t, config, { dockQuote }) : { dockQuote })
          }
        />
      </Row>
      <QuoteOptions t={t} config={config} update={update} on={on} />
    </>
  );
}

function QuoteOptions({
  t,
  config,
  update,
  on,
}: QuotesProps & { on: boolean }) {
  const quotes = config.quotes ?? [];
  const quotesFile = config.quotesFile ?? null;
  const [fileCount, setFileCount] = useState<number | null>(null);
  const ru = t.quotes === "Фразы";

  useEffect(() => {
    if (!quotesFile) {
      setFileCount(null);
      return;
    }
    let cancelled = false;
    countQuotesFile(quotesFile)
      .then((count) => {
        if (!cancelled) setFileCount(count);
      })
      .catch(() => {
        if (!cancelled) setFileCount(null);
      });
    return () => {
      cancelled = true;
    };
  }, [quotesFile]);

  const chooseFile = () => {
    const filterLabel = ru
      ? "Файлы цитат (*.md, *.txt)"
      : "Quotes files (*.md, *.txt)";
    pickQuotesFile(quotesFile, filterLabel, t.clockTargetAllFiles)
      .then((picked) => {
        if (picked) {
          update({ quotesFile: picked, quoteOffset: 0 });
        }
      })
      .catch(() => {});
  };

  const fileHint = quotesFile
    ? fileCount !== null
      ? `${quotesFile} (${fileCount})`
      : quotesFile
    : ru
      ? "Можно выбрать .md или .txt файл (нумерация и заголовки убираются автоматически)."
      : "Pick a .md or .txt file (numbering and headings are stripped automatically).";

  return (
    <div id="quotes-settings">
      <SubRow
        label={ru ? "Файл с цитатами (.md / .txt)" : "Quotes file (.md / .txt)"}
        hint={fileHint}
        open={on}
      >
        <div className="push-group">
          {quotesFile ? (
            <button
              type="button"
              className="push"
              onClick={() => update({ quotesFile: null, quoteOffset: 0 })}
            >
              {ru ? "Сбросить" : "Reset"}
            </button>
          ) : null}
          <button type="button" className="push" onClick={chooseFile}>
            {ru ? "Выбрать файл…" : "Choose file…"}
          </button>
        </div>
      </SubRow>
      <SubRow label={t.quotesList} hint={t.quotesListHint} stacked open={on}>
        {on ? (
          <QuotesField
            label={t.quotesList}
            saved={quotes}
            onSave={(quotes) => update({ quotes })}
          />
        ) : null}
      </SubRow>
      <SubRow
        label={t.quotesChange}
        open={on && (quotes.length > 1 || Boolean(quotesFile))}
      >
        <Segmented<QuoteChange>
          label={t.quotesChange}
          value={config.quoteChange ?? "never"}
          options={[
            { value: "never", label: t.quotesNever },
            { value: "custom", label: ru ? "Каждые N мин" : "Every N min" },
            { value: "hourly", label: t.quotesHourly },
            { value: "daily", label: t.quotesDaily },
          ]}
          onChange={(quoteChange) => update({ quoteChange })}
        />
      </SubRow>
      <SubRow
        label={ru ? "Интервал (минуты)" : "Interval (minutes)"}
        hint={ru ? "От 1 до 1440 минут" : "From 1 to 1440 minutes"}
        open={
          on &&
          (quotes.length > 1 || Boolean(quotesFile)) &&
          config.quoteChange === "custom"
        }
      >
        <input
          type="number"
          className="text-input"
          min={1}
          max={1440}
          style={{ width: "88px" }}
          aria-label={ru ? "Интервал (минуты)" : "Interval (minutes)"}
          value={config.quoteIntervalMinutes ?? 15}
          onChange={(event) => {
            const parsed = Number.parseInt(event.target.value, 10);
            if (!Number.isNaN(parsed)) {
              update({
                quoteIntervalMinutes: Math.max(1, Math.min(1440, parsed)),
              });
            }
          }}
        />
      </SubRow>
    </div>
  );
}

/** Keeps the text as typed: a blank line being written is not taken away. */
function QuotesField({
  label,
  saved,
  onSave,
}: {
  label: string;
  saved: string[];
  onSave: (quotes: string[]) => void;
}) {
  const [draft, setDraft] = useState(saved.join("\n"));
  return (
    <textarea
      className="text-input quotes-field"
      rows={FIELD_ROWS}
      dir="auto"
      aria-label={label}
      value={draft}
      onChange={(event) => {
        setDraft(event.target.value);
        onSave(quotesFrom(event.target.value));
      }}
    />
  );
}
