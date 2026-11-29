import { describe, it, expect } from 'vitest'
import { readFileSync } from 'fs'
import { join } from 'path'
import { RELEASE_NOTES, CHANGELOG_URL } from '../src/lib/releaseNotes'

describe('release notes', () => {
  it('shows exactly the two latest versions', () => {
    expect(RELEASE_NOTES).toHaveLength(2)
    expect(RELEASE_NOTES.map((release) => release.version)).toEqual(['v1.0.27', 'v1.0.26'])
  })

  it('has Simplified, Traditional and English notes for each release', () => {
    for (const release of RELEASE_NOTES) {
      expect(release.zh.length).toBeGreaterThan(0)
      expect(release.zhTW.length).toBeGreaterThan(0)
      expect(release.en.length).toBeGreaterThan(0)
      expect(release.zh).toHaveLength(release.en.length)
      expect(release.zhTW).toHaveLength(release.en.length)
    }
  })

  it('starts with the current package.json version', () => {
    const pkg = JSON.parse(
      readFileSync(join(__dirname, '..', 'package.json'), 'utf-8'),
    ) as { version: string }
    expect(RELEASE_NOTES[0].version).toBe(`v${pkg.version}`)
  })

  it('links to the project changelog over HTTPS', () => {
    expect(CHANGELOG_URL).toBe(
      'https://github.com/hetun925/LeePanel-Docker/blob/main/CHANGELOG.md',
    )
  })
})
