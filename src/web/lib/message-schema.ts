import { defaultSchema } from 'rehype-sanitize';

const remoteTags = new Set(['picture', 'source']);

export const messageSchema = {
  ...defaultSchema,
  tagNames: [...(defaultSchema.tagNames ?? []), 'u'].filter((tag) => !remoteTags.has(tag)),
  attributes: {
    ...defaultSchema.attributes,
    img: (defaultSchema.attributes?.img ?? []).map((name) =>
      name === 'src'
        ? (['src', /^\/api\/artifacts\/[a-f0-9-]+$/] satisfies [string, RegExp])
        : name,
    ),
  },
};
