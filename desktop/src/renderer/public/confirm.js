(function () {
  var api = window.foragerConfirm;
  var msgEl = document.getElementById("confirm-message");
  var cancelBtn = document.getElementById("cancel-btn");
  var approveBtn = document.getElementById("approve-btn");
  if (msgEl && api) {
    msgEl.textContent = "Confirm \"" + String(api.method || "") + "\" on this machine?";
  }
  if (cancelBtn) {
    cancelBtn.focus();
    cancelBtn.addEventListener("click", function () {
      if (api) api.decide(false);
    });
  }
  if (approveBtn) {
    approveBtn.addEventListener("click", function () {
      if (api) api.decide(true);
    });
  }
  window.addEventListener("keydown", function (e) {
    if (e.key === "Escape" && api) {
      api.decide(false);
    }
  });
})();
