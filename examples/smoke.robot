# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Test Cases ***
Repeat text
    ${answer}=    Evaluate    'ha' * 2
    Should Be Equal    ${answer}    haha
