# Screenshots

Where the images of a pull request or a review live, and for how long. Screenshots of the
interface are evidence for a reviewer, not documentation: they go out of date with the
next change.

## The rule

- **README images** (`docs/assets/readme/`) are the only screenshots that stay in the
  tree. They are taken again when the interface changes enough to make them wrong, and
  one set of files (light and dark) replaces the other.
- **A pull request's images** show what the change looks like (before and after, light
  and dark). Attach them to the description or a comment through GitHub's upload when you
  can: the image is hosted by GitHub and adds nothing to the repository. When you can't
  (an agent working from the command line has no upload), commit them to the pull request
  branch in `docs/assets/pr/<PR number>/` and link each one from the description by its
  commit permalink (`https://github.com/lorenzotricaricoo/Trama/blob/<commit>/docs/assets/pr/<PR number>/<file>.png?raw=true`),
  never by a branch name such as `main`.
- **A review's images** (`docs/assets/review/`, named `issue-<N>-<what>-<light|dark>.png`)
  follow the same rule: linked by permalink from the issue or the pull request they
  belong to.
- **How long.** Once the pull request is merged and the release that contains it is
  published, its images are removed from the tree in an ordinary pull request (the one
  that prepares the next release is a good place). The permalinks keep working, because a
  permalink points at a commit, and the commit stays reachable from the pull request that
  added it; a link by branch name would break, which is why it is not used. An image uploaded to GitHub needs no
  removal.
- **Size.** Prefer a crop of the part that changed over a full window, and a PNG no larger
  than about 300 KB. A set of more than about a dozen images is a sign to show less.
- No real meeting data, names or keys in an image: take it from `npm run dev:app` ("Trama
  Dev", with its own data folder, see the [README](../../README.md)) with invented content,
  never from the released app.

## Checking

`du -sh docs/assets/pr docs/assets/review` should be near zero between releases. A
reviewer who finds images of an already released pull request in the tree asks for their
removal.
