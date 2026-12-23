import { formatNumber } from '../lib/date-format';
import { useState } from 'react';
import {
  changedLines,
  skillDescriptionChars,
  skillTitle,
  type AddedSkillPreview,
} from '../../shared/memory';
import { clsx as cn } from 'clsx';
import { ChevronDown, FileCode } from './icons';
import { Notice } from './ui';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

const skillSource = (source: string) =>
  /^(~\/|https?:)/.test(source) ? uiText('common.from_2', { source }) : source;

function SkillDescription({ text }: { text: string }) {
  useInterfaceLanguage();
  const [open, setOpen] = useState(false);
  const long = text.length > skillDescriptionChars;
  return (
    <div className="memory-skill-quote">
      <p className={cn(long && !open && 'memory-skill-description')}>{text}</p>
      {long && (
        <button
          type="button"
          className="memory-skill-more"
          aria-expanded={open}
          onClick={() => setOpen(!open)}
        >
          {open ? uiText('common.show_less') : uiText('common.show_more')}
        </button>
      )}
    </div>
  );
}

export function SkillHeader({
  name,
  description,
  source,
  leftOut = [],
}: {
  name: string;
  description: string;
  source?: string;
  leftOut?: string[];
}) {
  useInterfaceLanguage();
  const meta = [
    ...(source ? [skillSource(source)] : []),
    ...(leftOut.length
      ? [uiText('skills.left_out', { items: leftOut.join(', ').replaceAll('-', '\u2011') })]
      : []),
  ];
  return (
    <>
      <div className="memory-skill-head">
        <h4 className="memory-text" tabIndex={-1}>
          {skillTitle(name)}
        </h4>
        {meta.length > 0 && <p className="memory-skill-meta">{meta.join(' · ')}</p>}
      </div>
      <SkillDescription text={description} />
    </>
  );
}

export function SkillBody({
  text,
  label = 'SKILL.md',
  open = false,
}: {
  text: string;
  label?: string;
  open?: boolean;
}) {
  useInterfaceLanguage();
  return (
    <details className="memory-skill-file" open={open}>
      <summary>
        <span className="memory-skill-file-name">
          <FileCode size={14} aria-hidden="true" />
          <span translate="no">{label}</span> · {formatNumber(text.length)}
          {'\u00a0'}
          {uiText('common.characters')}
        </span>
        <span className="memory-skill-file-toggle">
          <span className="memory-skill-file-view">{uiText('common.view')}</span>
          <span className="memory-skill-file-hide">{uiText('common.hide')}</span>
          <ChevronDown size={14} aria-hidden="true" />
        </span>
      </summary>
      <pre className="memory-skill-code" translate="no">
        {text}
      </pre>
    </details>
  );
}

export function AddedSkillReview({
  preview,
  source = true,
}: {
  preview: AddedSkillPreview;
  source?: boolean;
}) {
  useInterfaceLanguage();
  const replaces = preview.replaces;
  const diff = replaces ? changedLines(replaces.body, preview.body) : null;
  return (
    <>
      <SkillHeader
        name={preview.name}
        description={preview.description}
        source={source ? preview.source : undefined}
        leftOut={preview.leftOut}
      />
      {replaces && (
        <div className="memory-skill-changes">
          <p className="memory-meta">
            {replaces.source === preview.source
              ? uiText('skills.this_replaces_the_skill_you')
              : uiText('skills.this_replaces_the_skill_you_2', { source: replaces.source })}
          </p>
          {replaces.description !== preview.description && (
            <p className="memory-meta">
              {uiText('skills.when_to_use_it_was', { description: replaces.description })}
            </p>
          )}
          {replaces.body !== preview.body &&
            (diff === null ? (
              <p className="memory-meta">{uiText('skills.this_skill_is_too_long')}</p>
            ) : (
              diff.length > 0 && (
                <pre className="memory-skill-body">
                  {diff.map((line, index) => (
                    <span key={index} className={`memory-skill-${line.kind}`}>
                      {line.kind === 'added' ? '+ ' : '− '}
                      {line.text}
                      {'\n'}
                    </span>
                  ))}
                </pre>
              )
            ))}
        </div>
      )}
      {preview.warnings.map((warning) => (
        <Notice key={warning}>{warning}</Notice>
      ))}
      {preview.notes.map((note) => (
        <p key={note} className="memory-skill-meta">
          {note}
        </p>
      ))}
      <SkillBody
        text={preview.body}
        label={replaces ? uiText('common.new_skill_md') : 'SKILL.md'}
        open={preview.warnings.length > 0}
      />
      <p className="memory-skill-meta">{uiText('skills.nod_reads_it_before_a')}</p>
    </>
  );
}
