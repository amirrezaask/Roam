# Supplemental license texts

Cargo packages sometimes omit repository license files. The notices generator
uses the following pinned copies only for the exact package versions and VCS
revisions recorded in the script. It verifies the local file hashes.

| File | Source |
| --- | --- |
| cef-rs-MIT.txt | https://github.com/tauri-apps/cef-rs/blob/6c4b3df07387a600a2dc77e0a8cf2f4c87cdcb46/LICENSE-MIT |
| flatbuffers-Apache-2.0.txt | https://github.com/google/flatbuffers/blob/7e163021e59cca4f8e1e35a7c828b5c6b7915953/LICENSE |
| objc2-LICENSE.md | https://github.com/madsmtm/objc2/blob/d7d2fa23ceaa5e6096c923b081040e5d81b3b9df/LICENSE.md |
| MIT-SPDX.txt | https://github.com/spdx/license-list-data/blob/v3.26.0/text/MIT.txt |
| BSD-3-Clause-SPDX.txt | https://github.com/spdx/license-list-data/blob/v3.26.0/text/BSD-3-Clause.txt |

The objc2-encode revision has the same LICENSE.md. Both objc2 packages declare
MIT and link to the MIT license without supplying a copyright notice. SeaHash
4.1.0 declares MIT in its published manifest and supplies no license file;
its GitLab source was unavailable during review. The MIT and BSD SPDX texts
have their copyright placeholders removed. MIT line-end whitespace is normalized. Package authors are reported as
authors, without asserting a copyright notice. Review the missing original
copyright notices before publishing. The BSD and MIT texts also accompany
upstream notices for incorporated code.
