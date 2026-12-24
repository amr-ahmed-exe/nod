import { useId, useState } from 'react';
import type {
  JobOpening,
  JobOpeningChoice,
  JobOpeningOption,
  JobPerson,
} from '../../shared/job-companies';
import { Button, Input } from '../components/ui';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

const keyOf = (choice: JobOpeningChoice) => JSON.stringify(choice);
const another = 'another';

function optionText({ name, score, quick }: JobOpeningOption) {
  if (score === null) return name;
  return uiText(quick ? 'jobs.opening_option_quick' : 'jobs.opening_option', {
    name,
    score: score.toFixed(1),
  });
}

export function openingHint({ opening, draftInfo }: Pick<JobPerson, 'opening' | 'draftInfo'>) {
  if (!opening) return '';
  return [
    opening.closed
      ? uiText('jobs.opening_closed')
      : opening.by === 'guess'
        ? uiText('jobs.opening_guess')
        : '',
    opening.closed || opening.score === null
      ? ''
      : opening.quick
        ? uiText('jobs.opening_quick')
        : opening.score < 3
          ? uiText('jobs.opening_low', { score: opening.score.toFixed(1) })
          : '',
    draftInfo?.otherPosition ? uiText('jobs.opening_unnamed') : '',
  ]
    .filter(Boolean)
    .join(' ');
}

export function OpeningSelect({
  label,
  opening,
  openings,
  automatic = false,
  disabled,
  onChoose,
}: {
  label: string;
  opening: JobOpening | null;
  openings: JobOpeningOption[];
  automatic?: boolean;
  disabled: boolean;
  onChoose(choice: JobOpeningChoice | null): void;
}) {
  useInterfaceLanguage();
  const id = useId();
  const [typed, setTyped] = useState<string | null>(null);
  const guessed = opening?.by === 'guess';
  const chosen = opening && !(automatic && guessed) ? keyOf(opening.choice) : '';
  const listed = openings.some((entry) => keyOf(entry.choice) === chosen);
  return (
    <>
      <label className="jobs-inline-field jobs-opening" htmlFor={id}>
        <span>{label}</span>
        <select
          id={id}
          className="input"
          dir="auto"
          value={typed === null ? chosen : another}
          disabled={disabled}
          onChange={(event) => {
            const { value } = event.target;
            setTyped(value === another ? '' : null);
            if (value !== another) onChoose(value ? (JSON.parse(value) as JobOpeningChoice) : null);
          }}
        >
          {(automatic || !chosen) && (
            <option value="">
              {automatic
                ? opening && guessed
                  ? uiText('jobs.nod_picks_named', { name: opening.name })
                  : uiText('jobs.nod_picks')
                : uiText('jobs.choose_position')}
            </option>
          )}
          {opening && chosen && !listed && <option value={chosen}>{opening.name}</option>}
          {openings.map((entry) => (
            <option key={keyOf(entry.choice)} value={keyOf(entry.choice)}>
              {optionText(entry)}
            </option>
          ))}
          <option value={another}>{uiText('jobs.another_position')}</option>
        </select>
      </label>
      {typed !== null && (
        <form
          className="jobs-actions jobs-opening-typed"
          onSubmit={(event) => {
            event.preventDefault();
            setTyped(null);
            onChoose({ position: typed.trim() });
          }}
        >
          <Input
            autoFocus
            dir="auto"
            maxLength={160}
            aria-label={uiText('jobs.position')}
            placeholder={uiText('jobs.position_example')}
            value={typed}
            onChange={(event) => setTyped(event.target.value)}
          />
          <Button type="submit" size="sm" disabled={disabled || !typed.trim()}>
            {uiText('common.save_2')}
          </Button>
          <Button type="button" size="sm" variant="ghost" onClick={() => setTyped(null)}>
            {uiText('common.cancel')}
          </Button>
        </form>
      )}
    </>
  );
}
