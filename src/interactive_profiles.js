const profileButton = el("profile");
const profileMenu = el("profileMenu");
const profileEditor = el("profileEditor");
const profileDelete = el("profileDelete");
const profileGlyphs = {star:"★", moon:"☾", flower:"✿", bolt:"ϟ"};
const profileColorNames = ["Lavender", "Blue", "Emerald", "Amber", "Rose", "Slate"];
let profileState, currentProfile, editingProfile, profilePending = false;

function paintAvatar(node, profile) {
  node.style.setProperty("--avatar", profile.avatar_color);
  node.textContent = profileGlyphs[profile.avatar_icon]
    || [...profile.name.trim()][0]?.toUpperCase() || "P";
}

function renderProfiles() {
  const name = currentProfile?.name || "InPrivate";
  profileButton.classList.toggle("avatar", Boolean(currentProfile));
  profileButton.classList.toggle("private-badge", !currentProfile);
  profileButton.setAttribute("aria-label", name + " profiles");
  profileButton.title = name + " · Profiles";
  el("profileActiveName").textContent = name;
  el("profilePill").hidden = !currentProfile;
  el("profileManage").hidden = !currentProfile;
  if (currentProfile) {
    paintAvatar(profileButton, currentProfile);
    paintAvatar(el("profileLargeAvatar"), currentProfile);
  } else {
    profileButton.replaceChildren(icon("moon"), "InPrivate");
    el("profileLargeAvatar").replaceChildren(icon("moon"));
  }
  el("profileRemove").disabled = profileState.profiles.length < 2;
  el("profileAdd").disabled = !profileState.canAdd;
  const others = profileState.profiles.filter(profile => profile.id !== currentProfile?.id);
  el("profileOthers").hidden = !others.length;
  el("profileChoices").replaceChildren(...others.map(profile => {
    const button = create("button"), avatar = create("span"), name = create("span", profile.name);
    avatar.className = "avatar";
    avatar.setAttribute("aria-hidden", "true");
    paintAvatar(avatar, profile);
    button.append(avatar, name);
    button.onclick = () => submitProfile("open " + profile.id);
    return button;
  }));
}

function openProfileMenu() {
  if (!profileState || !profileMenu.hidden) return;
  profileButton.setAttribute("aria-expanded", "true");
  el("profileMenuError").hidden = true;
  el("profileBackdrop").hidden = profileMenu.hidden = false;
  send("profile-show");
  profileMenu.querySelector("button:not(:disabled):not([hidden] button)")?.focus();
}

function closeProfileMenu(returnFocus) {
  if (profileMenu.hidden && !profileEditor.open && !profileDelete.open) return;
  profileEditor.close();
  profileDelete.close();
  profileButton.setAttribute("aria-expanded", "false");
  el("profileBackdrop").hidden = profileMenu.hidden = true;
  send("profile-hide");
  if (returnFocus) profileButton.focus();
}

function useProfileDialog(dialog) {
  profileMenu.hidden = true;
  dialog.showModal();
}

function profileError(message) {
  const node = el(profileEditor.open ? "profileEditorError" : profileDelete.open ? "profileDeleteError" : "profileMenuError");
  node.textContent = message;
  node.hidden = false;
}

function setProfilePending(pending) {
  profilePending = pending;
  el("profileSave").disabled = el("profileDeleteConfirm").disabled = pending;
}

function submitProfile(request) {
  if (profilePending) return;
  setProfilePending(true);
  send("profile-" + request);
}

function handleProfiles(message) {
  if (message.profileState) {
    profileState = message.profileState;
    currentProfile = profileState.profiles.find(profile => profile.id === message.profileId);
    renderProfiles();
  } else if (message.profileDone) {
    setProfilePending(false);
    closeProfileMenu(false);
  } else if (message.profileError) {
    setProfilePending(false);
    profileError(message.profileError);
  } else if (message.closeProfile) {
    closeProfileMenu(true);
  } else {
    return false;
  }
  return true;
}

function profileOption(group, value, label, glyph, color) {
  const option = create("label"), input = create("input"), face = create("span", glyph);
  option.title = label;
  input.type = "radio";
  input.name = group;
  input.value = value;
  input.setAttribute("aria-label", label);
  face.className = "avatar";
  face.setAttribute("aria-hidden", "true");
  if (color) {
    face.style.setProperty("--avatar", color);
    face.style.setProperty("--glyph", "#fff");
  }
  option.append(input, face);
  return option;
}

function profileFormValues() {
  const fields = new FormData(el("profileForm"));
  return {
    name: el("profileName").value.trim(),
    avatar_color: fields.get("profileColor"),
    avatar_icon: fields.get("profileIcon")
  };
}

function editProfile(profile, edit) {
  editingProfile = edit;
  el("profileEditorTitle").textContent = edit ? "Edit profile" : "Create profile";
  el("profileSave").textContent = edit ? "Save changes" : "Create profile";
  el("profileName").value = profile.name;
  el("profileEditorError").hidden = true;
  el("profileColors").replaceChildren(...profileState.colors.map((color, i) =>
    profileOption("profileColor", color, profileColorNames[i], "", color)));
  el("profileIcons").replaceChildren(...profileState.icons.map(id =>
    profileOption("profileIcon", id, id === "initial" ? "First initial" : id, profileGlyphs[id] || "Aa")));
  el("profileForm").elements.profileColor.value = profile.avatar_color;
  el("profileForm").elements.profileIcon.value = profile.avatar_icon;
  paintAvatar(el("profilePreview"), profile);
  useProfileDialog(profileEditor);
  el("profileName").select();
}

profileButton.onclick = () => {
  if (profileMenu.hidden) openProfileMenu();
  else closeProfileMenu(true);
};
el("profileBackdrop").onclick = () => closeProfileMenu(true);
el("profileAdd").onclick = () => editProfile(profileState.suggested, false);
el("profileEdit").onclick = () => editProfile(currentProfile, true);
el("profileRemove").onclick = () => {
  el("profileDeleteDescription").textContent =
    "Delete " + currentProfile.name + " and its local browsing data? Its window will close.";
  el("profileDeleteError").hidden = true;
  useProfileDialog(profileDelete);
};
el("profileNewPrivate").onclick = () => submitProfile("private");
el("profileDeleteConfirm").onclick = () => submitProfile("delete");
el("profileEditorCancel").onclick = el("profileDeleteCancel").onclick = () => closeProfileMenu(true);
for (const dialog of [profileEditor, profileDelete]) {
  dialog.addEventListener("cancel", event => {
    event.preventDefault();
    closeProfileMenu(true);
  });
}
el("profileForm").oninput = () => paintAvatar(el("profilePreview"), profileFormValues());
el("profileForm").onsubmit = event => {
  event.preventDefault();
  const profile = profileFormValues();
  if (!profile.name) {
    profileError("Enter a profile name.");
    el("profileName").focus();
    return;
  }
  submitProfile((editingProfile ? "edit " : "create ") + JSON.stringify(profile));
};
