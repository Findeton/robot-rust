
# SPDX-FileCopyrightText: 2026 robot-rust contributors
# SPDX-License-Identifier: AGPL-3.0-only

*** Keywords ***
Length Should Be
    [Arguments]    ${items}    ${expected}
    ${actual} =    Get Length    ${items}
    Should Be Equal    ${actual}    ${expected}

Should Be Empty
    [Arguments]    ${items}
    Length Should Be    ${items}    ${0}
