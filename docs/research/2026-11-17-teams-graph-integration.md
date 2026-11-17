# Microsoft Graph and Teams meetings: what it adds for a desktop meeting-notes app

Research date: 2026-11-17. Sources: Microsoft Learn (Graph REST reference, Teams platform, Teams admin, Azure Communication Services) and support.microsoft.com only.

Scenario: a Tauri/Rust desktop app on Windows and macOS laptops that records mic and system audio itself and transcribes Indonesian/English. The tenant has admin-consented `OnlineMeetings.Read.All` and `OnlineMeetingTranscript.Read.All` (type not yet known) and has a dedicated service user account.

How to read this document:

- "Quoted" text is verbatim from the cited page as fetched on 2026-11-17.
- Learn pages were fetched as raw page text, so quotes from them are exact. The support.microsoft.com pages came back through a summarising fetcher, so those quotes are short fragments and are marked "(support page, fragment)".
- Page dates are given as `ms.date` / `updated_at` from the page metadata where it was visible.
- Confidence: **High** = stated explicitly on the owning page. **Medium** = inferred from several pages, or stated on a page that conflicts with another. **Low** = weak or indirect evidence.

## Answers at a glance

| # | Question | Answer | Confidence | Main source |
|---|----------|--------|------------|-------------|
| 1 | Indonesian as spoken language | Yes. "Indonesian (Indonesia)" is in the supported list for transcription and live captions. A meeting has one spoken language at a time; the multilingual speech recognition feature lists nine languages and Indonesian is not one of them. Code-switching inside an utterance is not addressed anywhere. | High (list), Medium (mixed speech) | [Teams admin: transcription and captions](https://learn.microsoft.com/en-us/microsoftteams/meeting-transcription-captions) |
| 2 | Transcript during the meeting through Graph | Graph is documented only as post-meeting retrieval ("after the meeting or call ends"). No page documents mid-meeting content. Live options that are documented: ACS Teams-interop captions (client SDK, real time), an application-hosted media bot (raw audio, server only), and Work IQ real-time transcripts (admin page only; no developer reference found). | Medium-High | [Teams platform: fetch transcripts](https://learn.microsoft.com/en-us/microsoftteams/platform/graph-api/meeting-transcripts/overview-transcripts) |
| 3 | Joining as software | Graph calls API needs a registered calling bot, application permissions of the `Calls.*` family, and a public HTTPS webhook; raw audio needs application-hosted media, which must run in C#/.NET on Windows Server in Azure. Not possible on a laptop. ACS can run on the client, but the JavaScript SDK is not supported in a webview on Windows or macOS, and ACS as a standalone offering retires on 2028-09-30 (Teams meeting interop stays, on a new SDK major version). The two consented permissions do not permit joining. | High | [Create call](https://learn.microsoft.com/en-us/graph/api/application-post-calls?view=graph-rest-1.0), [app-hosted media bots](https://learn.microsoft.com/en-us/microsoftteams/platform/bots/calls-and-meetings/requirements-considerations-application-hosted-media-bots) |
| 4 | Reading scope | `OnlineMeetings.Read.All` exists only as an application permission, so the consent is most likely application-type. Application access needs an application access policy granted per user (or tenant-wide), and every call is made "on behalf of that user" with that user's ID in the path. Delegated access reaches meetings the signed-in user organised or is invited to, but the consented pair has no delegated permission that can look up a meeting ID. Ad hoc calls need `CallTranscripts.Read.All`. Not metered since 2025-08-25. | High (permissions, policy), Medium (meeting types) | [Application access policy](https://learn.microsoft.com/en-us/graph/cloud-communication-online-meeting-application-access-policy), [Get onlineMeeting](https://learn.microsoft.com/en-us/graph/api/onlinemeeting-get?view=graph-rest-1.0) |
| 5 | Preconditions and blockers | Someone must start transcription (or recording, or auto-record). Graph access to transcripts is **off by default** at tenant level and returns `403` / `GraphAccessToTranscriptsDisabled`. Speaker attribution is separately **off by default** and returns `403` / `SpeakerAttributionNotAllowed` for `text/vtt`. Formats: WebVTT with `<v Speaker>` tags, or an unattributed text format. | High | [Manage transcript API access](https://learn.microsoft.com/en-us/microsoftteams/meeting-transcript-api-access), [Get callTranscript](https://learn.microsoft.com/en-us/graph/api/calltranscript-get?view=graph-rest-1.0) |
| 6 | Meeting metadata | `onlineMeeting` gives subject, start/end, organizer and invited attendees (UPN, role, identity). The documented example shows `subject: null` and `displayName: null`, so names may need a second lookup. Actual attendance needs `OnlineMeetingArtifact.Read.All`, which is not consented, and exists only after the meeting ends. | High (schema), Medium (what is populated) | [onlineMeeting resource](https://learn.microsoft.com/en-us/graph/api/resources/onlinemeeting?view=graph-rest-1.0) |

Three findings change the plan more than the rest:

1. **Admin consent alone returns 403 for transcripts.** A separate tenant setting, off by default, gates all Graph transcript access. A second setting, also off by default, gates speaker names.
2. **The consented permissions look like application permissions**, which need an application access policy before any call works, and need the organizer's (or an invitee's) user ID per meeting. A single service user only helps for meetings it organises or is invited to.
3. **Nothing in the consented set gives live data.** Live captions or audio need a different product (ACS, a media bot, or Work IQ) with its own permissions, hosting and cost.

## 1. Spoken languages

### Indonesian is supported for transcription and captions

The Teams admin page carries the list verbatim in a note under "Live transcription":

> "English (US), English (Canada), English (India), English (UK), English (Australia), English (New Zealand), Arabic (Saudi Arabia), Arabic (United Arab Emirates), Albanian (Albania), Bulgarian (Bulgaria), Catalan (Catalan), Chinese (Simplified, China), Chinese (Traditional, Hong Kong SAR), Chinese (Traditional, Taiwan), Croatian (Croatia), Czech (Czechia), Danish (Denmark), Dutch (Belgium), Dutch (Netherlands), Estonian (Estonia), Filipino (Philippines), Finnish (Finland), French (Canada), French (France), German (Germany), German (Switzerland), Greek (Greece), Hebrew (Israel), Hindi (India), Hungarian (Hungary), Icelandic (Iceland), **Indonesian (Indonesia)**, Italian (Italy), Japanese (Japan), Kazakh (Kazakhstan), Korean (Korea), Latvian (Latvia), Lithuanian (Lithuania), Malay (Malaysia), Maltese (Malta), Norwegian (Norway), Polish (Poland), Portuguese (Brazil), Portuguese (Portugal), Romanian (Romania), Russian (Russia), Serbian (Cyrillic, Serbia), Slovak (Slovakia), Slovenian (Slovenia), Spanish (Mexico), Spanish (Spain), Swedish (Sweden), Thai (Thailand), Turkish (Turkey), Ukrainian (Ukraine), Vietnamese (Vietnam), Welsh (United Kingdom)."

Source: https://learn.microsoft.com/en-us/microsoftteams/meeting-transcription-captions (ms.date 2026-07-06, updated 2026-11-07). The note is unlabelled on the page; it sits in the "Live transcription" section. Emphasis added.

The two end-user pages agree. Both list "Indonesian (Indonesia)" under "Supported languages":

- Transcription: https://support.microsoft.com/en-us/office/view-live-transcription-in-microsoft-teams-meetings-dc1a8f23-2e20-4684-885e-2152e06a4a8b
- Live captions: https://support.microsoft.com/en-us/office/use-live-captions-in-microsoft-teams-meetings-4be2d304-f675-4b57-8347-cbd000a21260

Indonesian is **not** in the translated-captions target list on the live captions page (31 entries; summarised by the fetcher, not quoted).

### Mixed Indonesian and English

- One spoken language applies to the whole meeting. "When you change the spoken language setting, the transcript and caption language will change for everyone." (support page, fragment; transcription page above)
- Teams detects a mismatch and prompts the organizer, co-organizer or transcript initiator to switch. This is a switch of the single meeting language, not parallel recognition. (support page, summarised)
- ACS states the same limit for Teams captions: "Basic captions allow only one spoken and one caption language for the call." Source: https://learn.microsoft.com/en-us/azure/communication-services/concepts/interop/enable-closed-captions
- The multilingual speech recognition feature lets "each participant ... select their own preferred spoken language" (support page, fragment). It is licensed with Teams Premium or Microsoft 365 Copilot. Its supported languages are listed as "English, Spanish, French, German, Italian, Portuguese, Chinese, Japanese, and Korean." Indonesian is not in that list. Source: https://support.microsoft.com/en-us/teams/meetings/multilingual-speech-recognition-in-microsoft-teams
- No page addresses one speaker switching between Indonesian and English inside a sentence.

The meeting's language is exposed in Graph as `meetingSpokenLanguageTag`: "Specifies the spoken language used during the meeting for recording and transcription purposes." Source: https://learn.microsoft.com/en-us/graph/api/resources/onlinemeeting?view=graph-rest-1.0

## 2. Timing: live or after the meeting

### Graph transcript APIs are documented as post-meeting

- "You can now configure your app to fetch Microsoft Teams transcripts and recordings after the meeting or call ends." and "Your app can fetch the transcript and recording for a meeting when it's generated after the meeting ends." Source: https://learn.microsoft.com/en-us/microsoftteams/platform/graph-api/meeting-transcripts/overview-transcripts (ms.date 2026-09-07, updated 2026-11-02)
- "You can get notified whenever a transcript or a recording is available after an online meeting or an ad hoc call." Source: https://learn.microsoft.com/en-us/graph/teams-changenotifications-callrecording-and-calltranscript (ms.date 2025-03-16, updated 2026-06-29)
- The real-time media page points to "Graph API meeting transcripts to access meeting content after transcription". Source: https://learn.microsoft.com/en-us/microsoftteams/platform/bots/calls-and-meetings/real-time-media-concepts
- The official bot sample on the meeting APIs page waits after the meeting-end event before fetching: "Wait 30 seconds for the transcript to become available" (code comment). Source: https://learn.microsoft.com/en-us/microsoftteams/platform/apps-in-teams-meetings/meeting-apps-apis

No fetched page says in so many words that `/content` fails or is empty while transcription is still running. The conclusion "not available mid-meeting" is an inference from every page describing retrieval only after the end. Confidence: Medium-High.

The docs also do not settle whether the trigger is the meeting ending or transcription being stopped. The wording is always "after the meeting ends" or "after an online meeting"; `callTranscript.endDateTime` is described as "Date and time at which the transcription ends". Whether a transcript stopped mid-meeting becomes readable before the meeting ends is not stated.

### Live options, one by one

| Mechanism | What it delivers | When | Notes |
|-----------|------------------|------|-------|
| Graph change notifications for transcripts | A `created` notification with transcript metadata (ID, `transcriptContentUrl`), optionally encrypted resource data | After the transcript is available | "The notification for a transcript is sent only if the subscription happens before the transcription starts." Delivered to a `notificationUrl` webhook; every example on the page uses an HTTPS endpoint on a server. [Source](https://learn.microsoft.com/en-us/graph/teams-changenotifications-callrecording-and-calltranscript) |
| Teams meeting app / bot APIs | Meeting start/end events, participant join/leave events, meeting details. A "Send real-time captions" API exists but it is inbound only (POST human CART captions into the meeting) | Real time for events | No API on the page reads live captions or transcript text. [Source](https://learn.microsoft.com/en-us/microsoftteams/platform/apps-in-teams-meetings/meeting-apps-apis) |
| Graph calls API, application-hosted media bot | Raw audio: "receives 50 audio frames per second", plus active/dominant speaker identification. No captions or transcript | Real time | Server only, see section 3. Microsoft: "Real-time Media bots are not recommended for AI agent scenarios." [Source](https://learn.microsoft.com/en-us/microsoftteams/platform/bots/calls-and-meetings/real-time-media-concepts) |
| ACS Teams-interop closed captions | Caption events with `speaker`, `spokenText`, `spokenLanguage`, `captionText`, `captionLanguage`, `timestamp`, and `resultType` (`partial` or `final`) | Real time, while the ACS participant is in the meeting | "These captions are only available during the call/meeting for the user that has selected to enable captions, Azure Communication Services does **not** store these captions anywhere." [Concept](https://learn.microsoft.com/en-us/azure/communication-services/concepts/interop/enable-closed-captions), [how-to](https://learn.microsoft.com/en-us/azure/communication-services/how-tos/calling-sdk/closed-captions-teams-interop-how-to) |
| Work IQ real-time transcripts | "Work IQ lets agents and apps, including ones your organization builds, receive the transcript of a Teams meeting or call while it's in progress." Speaker names included | Real time, only while transcription is already running | Confirmed only on the Teams admin page. No developer reference (endpoint, permission names, delivery shape) was found. See below. [Source](https://learn.microsoft.com/en-us/microsoftteams/meeting-transcript-api-access) |
| Meeting AI Insights API | AI summary, action items, mentions | After the meeting; "might take up to four hours" | Needs a Microsoft 365 Copilot licence per user. Not live. [Source](https://learn.microsoft.com/en-us/microsoftteams/platform/graph-api/meeting-transcripts/meeting-insights) |

### Work IQ real-time transcripts: what the admin page says

Source: https://learn.microsoft.com/en-us/microsoftteams/meeting-transcript-api-access (ms.date 2026-10-20, updated 2026-10-26)

- "The Work IQ access setting controls whether they can. It's independent of Microsoft Graph access, and it's off by default."
- "Work IQ access takes effect on November 14, 2026."
- "An app receives a real-time transcript only when these conditions are also met:
  - AI is allowed in the meeting ...
  - Transcription is running. Work IQ doesn't start transcription. ...
  - The app acts on behalf of a signed-in user and has the permissions it needs in Microsoft Entra ID.
  - Work IQ is enabled for that user's organization."
- "The organizer's organization decides. Work IQ uses the setting of the organization that organized the meeting"
- Enabled with `Set-CsTeamsMeetingConfiguration -EnableWorkIQTranscriptAccess $true -Identity Global`.

Related facts from the Work IQ developer pages:

- "Application-only authentication isn't supported." Delegated only. Source: https://learn.microsoft.com/en-us/microsoft-365/copilot/extensibility/work-iq/api-overview (ms.date 2026-08-20)
- "You pay for use of the Work IQ API through a usage-based model that uses Copilot Credits." Same source.
- "Work IQ API access is independent of Microsoft 365 Copilot licensing and available through usage-based billing." Source: https://learn.microsoft.com/en-us/microsoft-365/copilot/extensibility/work-iq/ (updated 2026-11-16)

None of the Work IQ developer pages read mentions real-time meeting transcripts. That covers the API overview, the Work IQ overview, and the [MCP tool reference](https://learn.microsoft.com/en-us/microsoft-365/copilot/extensibility/work-iq/mcp/tool-reference) (ms.date 2026-11-11), whose tools are request/response wrappers over Graph v1.0 paths plus Copilot `ask` and `retrieve`. The [Teams developer announcements](https://learn.microsoft.com/en-us/microsoftteams/platform/developer-announcements) page has no 2026 entry on real-time transcripts or Work IQ (first 100,000 of 114,528 characters read). Treat this as a lead to follow up, not as a ready integration path.

## 3. Joining a meeting as software

### Graph cloud communications calls API

Source: https://learn.microsoft.com/en-us/graph/api/application-post-calls?view=graph-rest-1.0 (this page is about 200,000 characters; only the first half was read, through a summarising fetcher)

- "Create call enables your bot to create a new outgoing peer-to-peer or group call, or join an existing meeting. You need to register the calling bot and go through the list of permissions needed."
- Permissions table: Delegated "Not supported." Application: least privileged `Calls.JoinGroupCalls.Chat` (resource-specific consent); higher `Calls.Initiate.All`, `Calls.InitiateGroupCall.All`, `Calls.JoinGroupCall.All`, `Calls.JoinGroupCallAsGuest.All`.
- "For a call with app-hosted media, you need the Calls.AccessMedia.All permission in addition to one of the permissions listed in the previous table."

Bot registration. Source: https://learn.microsoft.com/en-us/microsoftteams/platform/bots/calls-and-meetings/registering-calling-bot (ms.date 2026-06-10)

- The bot needs `supportsCalling` in the app manifest and a calling webhook: "update **Webhook (for calling)** with your HTTPS URL where you receive incoming notifications".
- "The Graph calls and online meetings APIs permissions require admin consent."
- `Calls.JoinGroupCall.All`: "The app is joined with the privileges of a directory user to meetings in your tenant." `Calls.JoinGroupCallasGuest.All`: "The app is joined as a guest to meetings in your tenant."

Media hosting. Source: https://learn.microsoft.com/en-us/graph/cloud-communications-media (ms.date 2024-11-07)

- Service-hosted media is for prompts, tone detection and short clips: "to play a custom prompt ... or to detect phone tones, record short voice clips, or perform any of the various Interactive Voice Response (IVR) scenarios". The page assigns live audio streams to application-hosted media only; that service-hosted media gives none is an inference from that split.
- Application-hosted media: "If you want your bot to access a live stream of your customers' audio and video to use for recording, transcribing, translating, or sentiment analysis ... consider hosting your media locally."
- "You **cannot** use the Media Access API to record or otherwise persist media content from calls or meetings that your application accesses, or data derived from that media content ... without first calling the updateRecordingStatus API".

Hosting requirements for application-hosted media. Source: https://learn.microsoft.com/en-us/microsoftteams/platform/bots/calls-and-meetings/requirements-considerations-application-hosted-media-bots (ms.date 2018-11-27, updated 2026-07-22)

- "Production application-hosted media bots must be deployed on a Windows Server guest Operating System (OS) in Azure. For non-production purposes such as development or testing, you might deploy bots on an on-premise Windows Server."
- "The bot must be developed using C# and deployed on Microsoft Azure. ... C++ and Node.js APIs don't support access to real-time media."
- "Each VM instance hosting an application-hosted media bot in Azure must be directly accessible from the internet using an instance-level public IP address (ILPIP)."
- "The bot can't be deployed as an Azure web app."

Conclusion: the Graph calls API cannot run on an end-user laptop. It needs a server, a public endpoint, and for audio a Windows Server VM in Azure with a .NET media library. It also gives audio, not captions.

### Azure Communication Services (ACS) Teams interop

Two identity models. Source: https://learn.microsoft.com/en-us/azure/communication-services/concepts/teams-interop (ms.date 2021-06-30, updated 2026-10-26)

- "**External user.** You control user authentication, and users of your custom applications don't need to have Microsoft Entra identities or Teams licenses."
- "**Teams user.** Microsoft Entra ID controls user authentication, and users of your custom application must have Teams licenses."
- For Teams users: "Developers then exchange authentication tokens from Microsoft Entra ID for access tokens via the Communication Services Identity SDK. ... You're encouraged to implement an exchange of tokens in your backend services".
- "All usage of Azure Communication Service APIs and SDKs increments Azure Communication Service billing meters."

External-user behaviour in a meeting. Source: https://learn.microsoft.com/en-us/azure/communication-services/concepts/join-teams-meeting (ms.date 2021-10-15, updated 2026-09-23)

- "When a BYOI user joins a Teams meeting, they're treated as an anonymous external user".
- "your application must have the meeting link to join"; display name is "labeled as "external"".
- "A Communication Service user won't be admitted to a Teams meeting until there is at least one Teams user present in the meeting. Once a Teams user is present, then the Communication Services user will wait in the lobby until explicitly admitted by a Teams user, unless the "Who can bypass the lobby?" meeting policy/setting is set to "Everyone"."
- "Anonymous Communication Services users can't add/remove participants to/from the meeting nor can they start recording or transcription for the meeting."

Captions. Source: https://learn.microsoft.com/en-us/azure/communication-services/concepts/interop/enable-closed-captions (ms.date 2023-03-22, updated 2026-09-23)

- "Closed captions can be accessed through Azure Communication Services client-side SDKs for Web, Windows, iOS and Android."
- Supported-scenarios table: "Enable captions in Teams meeting" is ticked for both "Azure Communication Services user" and "Microsoft 365 user with Azure Communication Services calling SDK".
- "captions enabled through Azure Communication Services follows the same policies that are defined in Teams for meetings and calls."
- The how-to exposes `supportedSpokenLanguages` at run time and `setSpokenLanguage`; "if contoso provides no language or an unsupported language, the spoken language defaults to `en-us`." The page does not list the languages, so Indonesian through ACS is not confirmed. [How-to](https://learn.microsoft.com/en-us/azure/communication-services/how-tos/calling-sdk/closed-captions-teams-interop-how-to)

Can ACS run on a laptop inside this app? Source: https://learn.microsoft.com/en-us/azure/communication-services/concepts/voice-video-calling/calling-sdk-features (ms.date 2025-05-01, updated 2026-09-23)

- SDKs listed: Web (JavaScript), Windows (.NET), iOS, Android. No native macOS SDK is listed on this page.
- JavaScript SDK support table: macOS has Chrome, Safari, Edge, Firefox and Electron ticked and **Webview crossed**; Windows has Chrome, Edge, Firefox and Electron ticked and **Webview crossed**.
- "Other types of embedded browsers or WebView on other OS platforms aren't officially supported, for example, GeckoView, Chromium Embedded Framework (CEF), Microsoft Edge WebView2. Running JavaScript Calling SDK on these platforms isn't actively tested, it might or might not work."

Tauri uses the system webview (WebView2 on Windows, WKWebView on macOS). Per the table above, that is an unsupported host for the ACS JavaScript SDK on both desktop platforms. ACS also needs an Azure resource, a token-issuing backend, and puts an extra visible participant in the meeting.

ACS platform status. Source: https://learn.microsoft.com/en-us/azure/communication-services/acs-retirement-and-breaking-changes-guide (ms.date 2026-08-18, updated 2026-10-29)

- "On September 23, 2026, Microsoft announced the retirement of Azure Communication Services (ACS) as a standalone offering, effective September 30, 2028."
- The Voice and Video Calling SDK and closed captions are in the "breaking change" group, not the retired group. They "will remain available, but they will be supported only when used with a supported Teams-aligned service", and "Microsoft Teams Meeting Interoperability" is one of the named services.
- "SDKs that contain breaking changes will indicate the change with a new major version number". An app built on ACS today must move to that version before 2028-09-30.
- On captions: "ACS closed captions is a client-side Calling SDK capability for displaying live captions in supported calls and meetings. After September 30, 2028, use it in supported Teams interoperability scenarios, subject to the applicable SDK capabilities, Teams licensing, and meeting or calling policies." and "Basic captions follow the applicable Teams entitlements and meeting or calling policies; Teams Premium isn't required solely for basic captioning."
- "Captions aren't automatically saved as a durable transcript. If your application stores caption data, you're responsible for the required user notifications, consent, and compliance".
- The ACS UI Library and ACS Chat (including chat for Teams meeting interop) are retired on 2028-09-30.

So the Teams-meeting captions path survives the retirement, but it is a platform under migration.

### Do the two consented permissions allow joining?

No. Joining uses the `Calls.*` application permissions above. The consented permissions are read-only:

- `OnlineMeetings.Read.All`: "Allows the app to read online meeting details in your organization, without a signed-in user."
- `OnlineMeetingTranscript.Read.All`: "Allows the app to read all transcripts of all online meetings, without a signed-in user." (application) / "Allows the app to read all transcripts of online meetings, on behalf of the signed-in user." (delegated)

Source: https://learn.microsoft.com/en-us/graph/permissions-reference (anchors `#onlinemeetingsreadall`, `#onlinemeetingtranscriptreadall`). The Learn page is too large to fetch; the text was read from its source file in the public docs repository, `microsoftgraph/microsoft-graph-docs-contrib`, `concepts/permissions-reference.md`, on 2026-11-17.

## 4. Reading scope with the two consented permissions

### Which permission type was consented

From the permissions reference (source file as above):

| Permission | Application | Delegated |
|------------|-------------|-----------|
| `OnlineMeetings.Read.All` | Yes, admin consent required | Does not exist ("-") |
| `OnlineMeetings.Read` | Does not exist | Yes, no admin consent required |
| `OnlineMeetingTranscript.Read.All` | Yes, admin consent required | Yes, admin consent required |
| `CallTranscripts.Read.All` | Yes, admin consent required | Yes, admin consent required |

`OnlineMeetings.Read.All` has no delegated form. If that exact name was consented, it is an application permission. `OnlineMeetingTranscript.Read.All` could be either and should be checked in the Entra admin centre.

### (a) Delegated, signed-in user

- List and get transcripts support delegated `OnlineMeetingTranscript.Read.All` on `/me/onlineMeetings/{meetingId}/transcripts`. [List transcripts](https://learn.microsoft.com/en-us/graph/api/onlinemeeting-list-transcripts?view=graph-rest-1.0)
- Who: "This API is also available to users who are part of the meeting calendar invite, which applies to both private chat meetings and channel meetings." [Get callTranscript](https://learn.microsoft.com/en-us/graph/api/calltranscript-get?view=graph-rest-1.0) (ms.date 2025-12-02, updated 2026-10-01)
- Finding the meeting ID under delegated auth needs `OnlineMeetings.Read` or `OnlineMeetings.ReadWrite`. Application permission is "Not supported" on the `/me/onlineMeetings` forms. [Get onlineMeeting](https://learn.microsoft.com/en-us/graph/api/onlinemeeting-get?view=graph-rest-1.0)
- So with only the consented pair, a delegated token can read a transcript if it already has the meeting ID, but has no consented permission to look that ID up.
- `getAllTranscripts` is "Not supported" for delegated. [getAllTranscripts](https://learn.microsoft.com/en-us/graph/api/onlinemeeting-getalltranscripts?view=graph-rest-1.0)

### (b) Application permissions

- "To use application permissions for this API, tenant administrators must create an application access policy and grant it to a user. It authorizes the app configured in the policy to fetch online meetings or online meeting artifacts on behalf of that user (with the user ID specified in the request path)." [List transcripts](https://learn.microsoft.com/en-us/graph/api/onlinemeeting-list-transcripts?view=graph-rest-1.0)
- The app acts as a specific user, so that user's relationship to the meeting matters: "the application can act on behalf of any user. Therefore, it is important to make sure that the user possesses the necessary privileges, such as being the organizer or co-organizer, to access the online meeting." [Application access policy](https://learn.microsoft.com/en-us/graph/cloud-communication-online-meeting-application-access-policy) (ms.date 2024-11-07)
- For lookup by meeting ID: "These request URLs accept both the organizer's and the invited attendee's user token (delegated permission) or user ID (app permission)." This sentence sits under the by-ID request form on the page. The page does not repeat it for the `JoinWebUrl` filter form. [Get onlineMeeting](https://learn.microsoft.com/en-us/graph/api/onlinemeeting-get?view=graph-rest-1.0)

Consequence for the service account: it gives access only to meetings where it is organizer or invitee. To read other people's meetings the policy must be granted to those users (or tenant-wide) and the app must call with their user IDs.

### Application access policy: how it is granted

Source: https://learn.microsoft.com/en-us/graph/cloud-communication-online-meeting-application-access-policy

```powershell
New-CsApplicationAccessPolicy -Identity Test-policy -AppIds "<app-client-id>" -Description "description here"
Grant-CsApplicationAccessPolicy -PolicyName Test-policy -Identity "<user-object-id>"
# or tenant-wide, for users without their own policy:
Grant-CsApplicationAccessPolicy -PolicyName Test-policy -Global
```

- Run by a tenant admin: "Connect to Skype for Business PowerShell with an administrator account." "Changes to application access policies can take up to 30 minutes to take effect".
- Supported permissions listed: `OnlineMeetings.Read.All`, `OnlineMeetings.ReadWrite.All`, `OnlineMeetingArtifact.Read.All`, `OnlineMeetingTranscript.Read.All`, `OnlineMeetingRecording.Read.All`, `VirtualEvent.Read.All`.
- Without it, the error body is `"code": "Forbidden", "message": "No application access policy found for this app"`. The page shows only the JSON body, with no HTTP status line and no `innerError.code`.

### Locating a meeting

| Method | Request | Permission | In consented set? |
|--------|---------|------------|-------------------|
| By join URL | `GET /users/{userId}/onlineMeetings?$filter=JoinWebUrl eq '{joinWebUrl}'` (URL-encoded) | App: `OnlineMeetings.Read.All` + policy. Delegated (`/me/...`): `OnlineMeetings.Read` | App: yes. Delegated: no |
| By join meeting ID | `...?$filter=joinMeetingIdSettings/joinMeetingId eq '{joinMeetingId}'` | Same as above | Same |
| By organizer, all transcripts | `GET /users/{id}/onlineMeetings/getAllTranscripts(meetingOrganizerUserId='{id}',startDateTime=...,endDateTime=...)` | App only: `OnlineMeetingTranscript.Read.All` | Yes, if application |
| Delta sync | `delta` on `getAllTranscripts` | Same | Same |
| Calendar event | `event.onlineMeeting.joinUrl` | `Calendars.Read` | No |
| Change notification | `users/{userId}/onlineMeetings/getAllTranscripts`, `communications/onlineMeetings/getAllTranscripts` (tenant, app only) | `OnlineMeetingTranscript.Read.All` | Yes, but needs a webhook endpoint |

Sources: [Get onlineMeeting](https://learn.microsoft.com/en-us/graph/api/onlinemeeting-get?view=graph-rest-1.0), [getAllTranscripts](https://learn.microsoft.com/en-us/graph/api/onlinemeeting-getalltranscripts?view=graph-rest-1.0) (ms.date 2026-08-13), [onlineMeetingInfo](https://learn.microsoft.com/en-us/graph/api/resources/onlinemeetinginfo?view=graph-rest-1.0), [change notifications](https://learn.microsoft.com/en-us/graph/teams-changenotifications-callrecording-and-calltranscript).

Notes:

- `getAllTranscripts`: "The request fails if you don't pass the function parameter **meetingOrganizerUserId**, or a filter clause with **MeetingOrganizer/User/Id**." There is no tenant-wide list call; the tenant-wide path exists only as a notification subscription.
- The `getAllTranscripts` page does not say whether an application access policy is needed. The policy page lists `OnlineMeetingTranscript.Read.All` as a governed permission.
- The desktop app sees the join URL locally (calendar or Teams window), so the join-URL filter is the natural lookup. It still needs a user ID for the path.

### Meeting types

| Type | Covered? | Evidence |
|------|----------|----------|
| Scheduled private meeting | Yes | "Retrieve the list of callTranscript objects associated with a scheduled onlineMeeting. This API supports the retrieval of call transcripts from all meeting types except live events." [List transcripts](https://learn.microsoft.com/en-us/graph/api/onlinemeeting-list-transcripts?view=graph-rest-1.0) |
| Channel meeting | Per-meeting list/get: yes, with `OnlineMeetingTranscript.Read.All` and a policy. `getAllTranscripts`: no | "For a channel meeting, use `OnlineMeetingTranscript.Read.All` with an application access policy." [Get callTranscript](https://learn.microsoft.com/en-us/graph/api/calltranscript-get?view=graph-rest-1.0). "This API currently doesn't support getting call transcripts from channel meetings." [getAllTranscripts](https://learn.microsoft.com/en-us/graph/api/onlinemeeting-getalltranscripts?view=graph-rest-1.0). Subscriptions: "doesn't currently support private channel meetings." |
| Meeting created by API with no calendar event | No | "This API doesn't support meetings created using the create onlineMeeting API that are not associated with an event on the user's calendar." [List transcripts](https://learn.microsoft.com/en-us/graph/api/onlinemeeting-list-transcripts?view=graph-rest-1.0) |
| 1:1 calls, group calls, PSTN ("ad hoc calls") | Not with the consented permissions | Separate `adhocCalls` API: "Represents an ad hoc call, including PSTN calls, one-to-one calls, and group calls." Needs `CallTranscripts.Read.All`. [adhocCall](https://learn.microsoft.com/en-us/graph/api/resources/adhoccall?view=graph-rest-1.0), [adhocCall getAllTranscripts](https://learn.microsoft.com/en-us/graph/api/adhoccall-getalltranscripts?view=graph-rest-1.0) |
| "Meet now" | Not stated | `onlineMeeting.meetingType` has values `adhoc`, `scheduled`, `recurring`, `broadcast`, `meetnow`. No page says whether a Meet now transcript is reached through `onlineMeetings` or `adhocCalls`. |
| Live events | No | "all meeting types except live events" |
| Meeting organised in another tenant | Not stated | See "Unverified". |
| Expired meeting | No | "This API works for a meeting only if the meeting has not expired." See the expiry table below. |

Meeting expiration. Source: https://learn.microsoft.com/en-us/microsoftteams/limits-specifications-teams#meeting-expiration (ms.date 2026-07-16, updated 2026-11-09)

| Meeting type | Time until meeting expiration |
|--------------|-------------------------------|
| Scheduled meeting (one time) | "60 days after meeting scheduled time" |
| Meet now (scheduled via calendar or channels) | "60 days after the link was created" |
| Meet now (scheduled via group chats) | "N/A" |
| Recurrent meetings with end date | "60 days from end date or 60 days from last occurrence, whichever is longer" |
| Recurrent meeting with no end date | "1 year after the last access, joined, or meeting updated" |

"When a meeting is joined or updated before its expiration limit, an extra 60 days are added to the expiration limit (except for Meet now meetings)." The table is marked "(**Public preview**)" on the page. The Graph resource page words it as "set to 60 days after the meeting's start or end time". The same limits page states "Teams live events retired on June 30, 2026."

The app should therefore fetch transcripts soon after a meeting, not weeks later.

### Licensing and metering

- "Starting August 25, 2025, the Teams APIs are no longer metered, and no billing configuration is required to use these APIs." Source: https://learn.microsoft.com/en-us/graph/metered-api-list (ms.date 2025-08-06). The same notice heads the [Teams platform transcripts page](https://learn.microsoft.com/en-us/microsoftteams/platform/graph-api/meeting-transcripts/overview-transcripts).
- The older "payment models and licensing requirements" page, `https://learn.microsoft.com/en-us/graph/teams-licenses`, now redirects to the Graph documentation hub, so its former licence wording could not be checked.
- Meeting AI Insights is the exception: "users must have a Microsoft 365 Copilot license."

## 5. Preconditions and blockers

### What must happen for a transcript to exist

- Transcription must be started. "When you record a meeting, transcription starts automatically." and a manual "Transcribe" option (support page, fragments). [Source](https://support.microsoft.com/en-us/office/view-live-transcription-in-microsoft-teams-meetings-dc1a8f23-2e20-4684-885e-2152e06a4a8b)
- Who can start or stop, from the same page's table: "Organizer | Yes ..." and "Person from same organization | Yes ...", while "Person from another tenant | No ..." and "Anonymous | No ..." (support page, fragments).
- Policy on both sides: "Transcription is both a per-organizer and per-user policy setting. For meetings and events to include transcripts, the organizer must have this setting turned on. The user who starts the recording or transcript must also have this setting turned on." The Teams admin centre toggle "is **On** by default for new policies"; PowerShell `Set-CsTeamsMeetingPolicy -AllowTranscription $true`. [Source](https://learn.microsoft.com/en-us/microsoftteams/meeting-transcription-captions)
- Automatic: "Meetings can be set to record automatically when they start. Normally, the meeting organizer makes this choice when they create the meeting." It can be enforced with a meeting template or sensitivity label. "Customers with a Microsoft 365 Education A1 subscription don't have the option to record and transcribe meetings automatically." [Source](https://learn.microsoft.com/en-us/microsoftteams/manage-meeting-recording-options) (ms.date 2024-11-12, updated 2026-08-18)
- In Graph: `allowTranscription` ("Indicates whether transcription is enabled for the meeting.") and `recordAutomatically` ("Indicates whether to record the meeting automatically."). The AI Insights page says a meeting can be set "to autotranscribe or autorecord programmatically using the update onlineMeeting API". The update page was not read; that it needs a write permission such as `OnlineMeetings.ReadWrite.All` is an inference from the permission names.
- Copilot interaction: "When organizers turn off Microsoft Copilot in Teams meetings and events, recording and transcription are also turned off." [Source](https://learn.microsoft.com/en-us/microsoftteams/meeting-transcription-captions)
- Lifetime: "By default, meeting recordings and transcripts are deleted after 120 days." [Source](https://learn.microsoft.com/en-us/microsoftteams/manage-meeting-recording-options)
- Storage: "stored in the meeting organizer's OneDrive for Business" (support page, fragment).

### Tenant controls that block Graph access

Source: https://learn.microsoft.com/en-us/microsoftteams/meeting-transcript-api-access (ms.date 2026-10-20, updated 2026-10-26)

- "By default, Microsoft Graph access is off, so agents and apps can't access meeting transcripts, regardless of app-level permissions."
- Teams admin centre: Meetings > Meeting settings > Transcript API access > "Microsoft Graph access".
- "To include speaker attribution in transcripts accessed through Graph API, turn the **Include speaker attribution** toggle **On**. By default, this setting is off."
- PowerShell: `Set-CsTeamsMeetingConfiguration -EnableGraphTranscriptAccess $true -EnableAttributedTranscripts $true -Identity Global`

Timeline, from the Graph page: "The `application/vnd.microsoft.graph.transcript+text` format and the related tenant administrator controls take effect at the end of July 2026." [Get callTranscript](https://learn.microsoft.com/en-us/graph/api/calltranscript-get?view=graph-rest-1.0)

The Teams developer announcements page dates the rollout: public preview on June 30, 2026, and on July 30, 2026 "New controls governing access to meeting transcripts are now generally available to tenant administrators in Teams Admin Center." It adds: "Developers should ensure their agents and apps ... gracefully handle denied access, and correctly handle the non-attributed transcript format." [Source](https://learn.microsoft.com/en-us/microsoftteams/platform/developer-announcements) (read through a summarising fetcher)

Error codes. Microsoft: "Branch on the `innerError.code` value, not the message text."

| Condition | HTTP | `error.code` | `innerError.code` or message | Scope |
|-----------|------|--------------|------------------------------|-------|
| Graph access to transcripts off | 403 | `Forbidden` | `GraphAccessToTranscriptsDisabled` | "all transcript requests (metadata, `metadataContent`, and `content`)", `getAllTranscripts`, and creating or renewing transcript subscriptions. "There is no request-side workaround". |
| Speaker attribution off, `text/vtt` requested | 403 | `Forbidden` | `SpeakerAttributionNotAllowed` | `/content` only. "Retry the same request asking for the unattributed format". Metadata requests are unaffected. |
| No application access policy | Not shown on the page (403 implied by the code) | `Forbidden` | No inner code shown; message "No application access policy found for this app" | Application-permission calls to online meeting APIs. |
| Filter sent with a delta token | 400 | | `DeltaFilterNotAllowed` | `getAllTranscripts` delta. |

Sources: [Get callTranscript](https://learn.microsoft.com/en-us/graph/api/calltranscript-get?view=graph-rest-1.0), [getAllTranscripts](https://learn.microsoft.com/en-us/graph/api/onlinemeeting-getalltranscripts?view=graph-rest-1.0), [change notifications](https://learn.microsoft.com/en-us/graph/teams-changenotifications-callrecording-and-calltranscript), [application access policy](https://learn.microsoft.com/en-us/graph/cloud-communication-online-meeting-application-access-policy).

### Formats returned

Source: https://learn.microsoft.com/en-us/graph/api/calltranscript-get?view=graph-rest-1.0

| Format | Speaker names | How to select |
|--------|---------------|---------------|
| `text/vtt` (default) | Yes: "WebVTT with timestamped utterances and `<v Speaker>` voice tags" | `Accept` header or `$format` |
| `application/vnd.microsoft.graph.transcript+text` | No: "Timestamped utterances only, without `<v Speaker>` voice tags" | `Accept` header only |

- "The docx format for transcripts is deprecated as of May 31, 2023."
- `metadataContent`: "The time-aligned metadata of the utterances in the transcript." [callTranscript](https://learn.microsoft.com/en-us/graph/api/resources/calltranscript?view=graph-rest-1.0)
- Transcript metadata carries `meetingId`, `callId`, `createdDateTime`, `endDateTime`, `meetingOrganizer`, `transcriptContentUrl`. A meeting can have several transcripts (the documented example returns three for one meeting).

## 6. Meeting metadata for pre-filling title and participants

### From `onlineMeeting` (covered by `OnlineMeetings.Read.All`, application, with a policy)

Source: https://learn.microsoft.com/en-us/graph/api/resources/onlinemeeting?view=graph-rest-1.0 (ms.date 2024-11-01, updated 2026-07-23)

| Property | Description on the page |
|----------|-------------------------|
| `subject` | "The subject of the online meeting." |
| `startDateTime`, `endDateTime` | "The meeting start time in UTC." / "The meeting end time in UTC." Probably the scheduled times (inference; the page does not say). |
| `participants` | "The participants associated with the online meeting, including the organizer and the attendees." |
| `meetingType` | `adhoc`, `scheduled`, `recurring`, `broadcast`, `meetnow` |
| `joinWebUrl`, `joinMeetingIdSettings` | Join link and meeting ID |
| `meetingSpokenLanguageTag` | Spoken language for recording and transcription |
| `allowTranscription`, `recordAutomatically` | Whether a transcript can or will exist |
| `chatInfo` | Meeting chat thread |

Each participant is a `meetingParticipantInfo` with `identity` ("Identity information of the participant."), `role` and `upn` ("User principal name of the participant."). Source: https://learn.microsoft.com/en-us/graph/api/resources/meetingparticipantinfo?view=graph-rest-1.0

Caveats:

- `participants` describes who is associated with the meeting object, not who actually joined.
- The documented response for lookup by `joinWebUrl` shows `"subject": null`, `"attendees": []`, and the organizer with a `upn` but `"displayName": null`. The docs do not say when these are populated. Plan for a UPN-only result. Resolving display names would be a separate directory lookup with its own permission; that was not researched. Source: [Get onlineMeeting, example 3](https://learn.microsoft.com/en-us/graph/api/onlinemeeting-get?view=graph-rest-1.0#example-3-retrieve-an-online-meeting-by-joinweburl)

### Attendance reports (not covered by the consented permissions)

- Permission: `OnlineMeetingArtifact.Read.All`, delegated or application (application needs a policy). [List attendance reports](https://learn.microsoft.com/en-us/graph/api/meetingattendancereport-list?view=graph-rest-1.0)
- "They're only available when the meeting ends." and "Only the meeting organizer can access them." They "include guest and federated users". [Online meeting artifacts](https://learn.microsoft.com/en-us/graph/cloud-communications-online-meeting-artifacts)
- Per attendee: `emailAddress`, `identity`, `role` (`None`, `Attendee`, `Presenter`, `Organizer`), `attendanceIntervals`, `totalAttendanceInSeconds`. [attendanceRecord](https://learn.microsoft.com/en-us/graph/api/resources/attendancerecord?view=graph-rest-1.0)

This is post-meeting only, so it can correct a participant list afterwards but cannot pre-fill one.

### Other routes

- Speaker names appear in the VTT `<v Speaker>` tags once a transcript exists and speaker attribution is enabled.
- A calendar event carries the title and attendee list and needs `Calendars.Read`, which is not consented.

## Conflicts between primary sources

1. **ACS captions in Teams meetings.** The ACS join page lists under limitations: "The Calling SDK doesn't currently support closed captions for Teams meetings." ([join-teams-meeting](https://learn.microsoft.com/en-us/azure/communication-services/concepts/join-teams-meeting), ms.date 2021-10-15). The captions concept page and the how-to both document the feature as supported ([enable-closed-captions](https://learn.microsoft.com/en-us/azure/communication-services/concepts/interop/enable-closed-captions), ms.date 2023-03-22; how-to ms.date 2025-06-28). The newer, feature-owning pages are followed here.
2. **Ad hoc calls, beta or v1.0.** The Teams platform page says "These APIs support private chat meetings, channel meetings, and ad hoc calls only in beta." The `adhocCall` resource and its `getAllTranscripts` are published under the v1.0 reference.
3. **Admin toggle default.** The list and get transcript pages describe the tenant setting as something an administrator "has turned off". The Teams admin page says "By default, Microsoft Graph access is off", and the `getAllTranscripts` page says "A tenant administrator must enable Microsoft Graph API access to meeting transcripts before apps can retrieve them." The admin page owns the setting and is followed here. Whether a tenant that used these APIs before July 2026 was left on or off was not stated.

## Pages read and their dates

`ms.date` / `updated_at` from page metadata. Dates were not visible for support.microsoft.com pages or for pages read through the summarising fetcher.

| Page | ms.date | updated_at |
|------|---------|------------|
| [callTranscript resource](https://learn.microsoft.com/en-us/graph/api/resources/calltranscript?view=graph-rest-1.0) | 2025-12-02 | 2026-06-29 |
| [List transcripts](https://learn.microsoft.com/en-us/graph/api/onlinemeeting-list-transcripts?view=graph-rest-1.0) | 2025-12-02 | 2026-06-29 |
| [Get callTranscript](https://learn.microsoft.com/en-us/graph/api/calltranscript-get?view=graph-rest-1.0) | 2025-12-02 | 2026-10-01 |
| [onlineMeeting: getAllTranscripts](https://learn.microsoft.com/en-us/graph/api/onlinemeeting-getalltranscripts?view=graph-rest-1.0) | 2026-08-13 | 2026-08-21 |
| [adhocCall resource](https://learn.microsoft.com/en-us/graph/api/resources/adhoccall?view=graph-rest-1.0) | 2026-02-27 | 2026-03-23 |
| [adhocCall: getAllTranscripts](https://learn.microsoft.com/en-us/graph/api/adhoccall-getalltranscripts?view=graph-rest-1.0) | 2026-02-27 | 2026-06-29 |
| [Get onlineMeeting](https://learn.microsoft.com/en-us/graph/api/onlinemeeting-get?view=graph-rest-1.0) | 2024-11-01 | 2026-10-28 |
| [onlineMeeting resource](https://learn.microsoft.com/en-us/graph/api/resources/onlinemeeting?view=graph-rest-1.0) | 2024-11-01 | 2026-07-23 |
| [meetingParticipantInfo](https://learn.microsoft.com/en-us/graph/api/resources/meetingparticipantinfo?view=graph-rest-1.0) | 2024-07-22 | 2025-01-16 |
| [onlineMeetingInfo](https://learn.microsoft.com/en-us/graph/api/resources/onlinemeetinginfo?view=graph-rest-1.0) | 2024-04-03 | 2024-11-27 |
| [List meetingAttendanceReports](https://learn.microsoft.com/en-us/graph/api/meetingattendancereport-list?view=graph-rest-1.0) | 2024-05-17 | 2026-10-28 |
| [attendanceRecord](https://learn.microsoft.com/en-us/graph/api/resources/attendancerecord?view=graph-rest-1.0) | 2026-10-06 | 2026-10-30 |
| [Online meeting artifacts](https://learn.microsoft.com/en-us/graph/cloud-communications-online-meeting-artifacts) | 2024-11-22 | 2025-08-06 |
| [Application access policy](https://learn.microsoft.com/en-us/graph/cloud-communication-online-meeting-application-access-policy) | 2024-11-07 | 2025-08-06 |
| [Change notifications for transcripts](https://learn.microsoft.com/en-us/graph/teams-changenotifications-callrecording-and-calltranscript) | 2025-03-16 | 2026-06-29 |
| [Choose a media hosting option](https://learn.microsoft.com/en-us/graph/cloud-communications-media) | 2024-11-07 | 2025-08-06 |
| [Metered APIs list](https://learn.microsoft.com/en-us/graph/metered-api-list) | 2025-08-06 | 2026-04-03 |
| [Create call](https://learn.microsoft.com/en-us/graph/api/application-post-calls?view=graph-rest-1.0) | not visible | not visible |
| [Teams platform: fetch transcripts](https://learn.microsoft.com/en-us/microsoftteams/platform/graph-api/meeting-transcripts/overview-transcripts) | 2026-09-07 | 2026-11-02 |
| [Teams platform: meeting AI insights](https://learn.microsoft.com/en-us/microsoftteams/platform/graph-api/meeting-transcripts/meeting-insights) | 2026-06-18 | 2026-11-03 |
| [Teams platform: meeting apps APIs](https://learn.microsoft.com/en-us/microsoftteams/platform/apps-in-teams-meetings/meeting-apps-apis) | 2026-06-18 | 2026-10-22 |
| [Teams platform: real-time media concepts](https://learn.microsoft.com/en-us/microsoftteams/platform/bots/calls-and-meetings/real-time-media-concepts) | 2026-02-03 | 2026-05-29 |
| [Teams platform: application-hosted media bots](https://learn.microsoft.com/en-us/microsoftteams/platform/bots/calls-and-meetings/requirements-considerations-application-hosted-media-bots) | 2018-11-27 | 2026-07-22 |
| [Teams platform: register calling bot](https://learn.microsoft.com/en-us/microsoftteams/platform/bots/calls-and-meetings/registering-calling-bot) | 2026-06-10 | 2026-08-03 |
| [Teams platform: developer announcements](https://learn.microsoft.com/en-us/microsoftteams/platform/developer-announcements) | not visible | not visible |
| [Teams admin: transcript API access](https://learn.microsoft.com/en-us/microsoftteams/meeting-transcript-api-access) | 2026-10-20 | 2026-10-26 |
| [Teams admin: transcription and captions](https://learn.microsoft.com/en-us/microsoftteams/meeting-transcription-captions) | 2026-07-06 | 2026-11-07 |
| [Teams admin: recording and transcription options](https://learn.microsoft.com/en-us/microsoftteams/manage-meeting-recording-options) | 2024-11-12 | 2026-08-18 |
| [Teams admin: limits and specifications](https://learn.microsoft.com/en-us/microsoftteams/limits-specifications-teams) | 2026-07-16 | 2026-11-09 |
| [Work IQ overview](https://learn.microsoft.com/en-us/microsoft-365/copilot/extensibility/work-iq/) | 2026-10-26 | 2026-11-16 |
| [Work IQ API overview](https://learn.microsoft.com/en-us/microsoft-365/copilot/extensibility/work-iq/api-overview) | 2026-08-20 | 2026-08-21 |
| [Work IQ MCP tool reference](https://learn.microsoft.com/en-us/microsoft-365/copilot/extensibility/work-iq/mcp/tool-reference) | 2026-11-11 | 2026-11-13 |
| [ACS: Teams interoperability](https://learn.microsoft.com/en-us/azure/communication-services/concepts/teams-interop) | 2021-06-30 | 2026-10-26 |
| [ACS: Teams meeting interoperability](https://learn.microsoft.com/en-us/azure/communication-services/concepts/join-teams-meeting) | 2021-10-15 | 2026-09-23 |
| [ACS: closed captions, Teams interop (concept)](https://learn.microsoft.com/en-us/azure/communication-services/concepts/interop/enable-closed-captions) | 2023-03-22 | 2026-09-23 |
| [ACS: closed captions, Teams interop (how-to)](https://learn.microsoft.com/en-us/azure/communication-services/how-tos/calling-sdk/closed-captions-teams-interop-how-to) | 2025-06-28 | 2026-09-23 |
| [ACS: Calling SDK overview](https://learn.microsoft.com/en-us/azure/communication-services/concepts/voice-video-calling/calling-sdk-features) | 2025-05-01 | 2026-09-23 |
| [ACS: retirement and breaking changes guide](https://learn.microsoft.com/en-us/azure/communication-services/acs-retirement-and-breaking-changes-guide) | 2026-08-18 | 2026-10-29 |
| support.microsoft.com: [live transcription](https://support.microsoft.com/en-us/office/view-live-transcription-in-microsoft-teams-meetings-dc1a8f23-2e20-4684-885e-2152e06a4a8b), [live captions](https://support.microsoft.com/en-us/office/use-live-captions-in-microsoft-teams-meetings-4be2d304-f675-4b57-8347-cbd000a21260), [multilingual speech recognition](https://support.microsoft.com/en-us/teams/meetings/multilingual-speech-recognition-in-microsoft-teams) | not visible | not visible |

## Unverified / could not confirm

- **Work IQ real-time transcript developer surface.** Only the Teams admin page describes it. No page with the endpoint, permission names, transport, latency or payload was found. Whether it is usable from a desktop app is unknown.
- **Whether transcript content can be fetched while transcription is still running**, and whether stopping transcription mid-meeting makes it readable before the meeting ends. No page states this either way.
- **HTTP status of the "No application access policy" error.** The page shows the JSON body only.
- **Meetings organised in another tenant.** No primary page covers Graph access to such meetings or their transcripts. The only related statements are that the transcript is stored in the organizer's OneDrive, that a "Person from another tenant" can view but not start, stop or download a transcript in the Teams client, and that for Work IQ "the organizer's organization decides".
- **"Meet now" meetings.** Not stated whether transcripts are reached through `onlineMeetings` or `adhocCalls`.
- **Whether `getAllTranscripts` needs an application access policy.** Not stated on its page.
- **Whether the `JoinWebUrl` filter works with an invitee's user ID** (as opposed to the organizer's). The "organizer's and the invited attendee's" sentence is attached to the by-ID form only.
- **When `subject`, `attendees` and `displayName` are populated** on `onlineMeeting`. The documented example shows them empty or null.
- **Licence needed for basic transcription.** The pages read name Teams Premium or Copilot only for translation, multilingual recognition, and "who can record and transcribe". No baseline licence statement was found.
- **Indonesian through ACS captions.** The SDK returns `supportedSpokenLanguages` at run time; the docs do not list them.
- **ACS raw audio access** for a client participant. A "raw media access" quickstart is referenced but was not read.
- **ACS after the breaking-change SDK release.** The retirement guide says the Calling SDK and captions continue for Teams meeting interop, under a new major SDK version. What changes in that version, and whether the external-user (BYOI) join model is kept, was not checked.
- **`teams-licenses` page.** Redirects to the Graph hub; former licence requirements could not be checked.
- **Create call page.** Only the first half was read, and through a summarising fetcher. The permissions table and notes are quoted from that summary.
- **Permission descriptions.** Read from the public source repository of the Learn permissions reference, not from the rendered Learn page.
- **support.microsoft.com quotes.** These came through a summarising fetcher that returns short fragments. The Indonesian entry is corroborated by the verbatim Learn list; other fragments should be re-read in a browser before being relied on.
- **Forum answers were excluded.** Several Microsoft Q&A threads surfaced in search (for example on cross-tenant access and on transcripts returning 403 after July 2026). They are not primary sources and nothing here relies on them.
