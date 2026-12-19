import { createController } from './controller.js';

const controller = createController(chrome);

chrome.runtime.onMessage.addListener((message, sender, sendResponse) => {
  if (sender.id !== chrome.runtime.id) return false;
  void controller.handlePopupMessage(message).then(sendResponse);
  return true;
});

controller.start();
